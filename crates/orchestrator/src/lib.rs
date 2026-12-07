use chrono::Utc;
use godmode_core::{TaskCommand, TurnCommand, WorkerCommand};
use godmode_cost::{
    calculate_for_provider_model, evaluate_preflight_budget, pricing_catalog, PreflightBudgetInput,
};
use godmode_providers::ChatMessage;
use godmode_runtime::{RunningTurn, TurnRuntime};
use godmode_store::{
    CreateProjectInput, CreateTaskInput, CreateTurnInput, SqliteStore, StoreError,
    TaskTransitionInput,
};
use godmode_types::{
    Actor, ActorKind, CancellationReason, CancellationRequest, CostStatus, EventEnvelope, EventId,
    EventPayload, IsolationMode, Provenance, ProvenanceSource, ProviderStreamEvent,
    ProviderStreamPayload, RecoveryState, Sensitivity, TaskId, TurnId, UsageCostRecord,
    UsageRecordStatus, UsageTokens,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use thiserror::Error;
use tokio_stream::StreamExt;

pub const ARCHITECTURE_ROLE: &str = "deterministic orchestration scheduler seat";
pub const CANONICAL_TASK_STATE_COUNT: usize = 10;
pub const CONTRACT_VERSION: u8 = godmode_types::EventEnvelope::VERSION;

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Runtime(#[from] godmode_runtime::RuntimeError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("preflight budget rejected the turn")]
    BudgetPreflightRejected,
}

pub type OrchestratorResult<T> = Result<T, OrchestratorError>;

pub struct TurnOrchestrator {
    store: SqliteStore,
    runtime: TurnRuntime,
}

#[derive(Debug, Clone)]
pub struct LifecycleTurnInput {
    pub project_root: String,
    pub project_name: String,
    pub task_title: String,
    pub prompt: String,
    pub provider_id: String,
    pub model_id: String,
    pub hard_cap_micro_usd: Option<u64>,
    pub preflight_estimate_micro_usd: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleOutcome {
    Completed,
    Failed,
    Cancelled(CancellationReason),
}

#[derive(Debug, Clone)]
pub struct LifecycleResult {
    pub task_id: TaskId,
    pub turn_id: TurnId,
    pub outcome: LifecycleOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryProjectionItem {
    pub turn_id: String,
    pub state: RecoveryState,
    pub decision: String,
    pub generation: Option<u64>,
}

impl TurnOrchestrator {
    pub fn new(store: SqliteStore, runtime: TurnRuntime) -> Self {
        Self { store, runtime }
    }

    pub fn open(database_path: impl AsRef<Path>, runtime: TurnRuntime) -> Result<Self, StoreError> {
        Ok(Self {
            store: SqliteStore::open(database_path)?,
            runtime,
        })
    }

    pub fn store(&self) -> &SqliteStore {
        &self.store
    }

    pub fn runtime(&self) -> &TurnRuntime {
        &self.runtime
    }

    pub async fn run_lifecycle_turn(
        &self,
        input: LifecycleTurnInput,
    ) -> OrchestratorResult<LifecycleResult> {
        if evaluate_preflight_budget(PreflightBudgetInput {
            cost_status: CostStatus::Estimated,
            estimated_cost_micro_usd: Some(input.preflight_estimate_micro_usd),
            hard_cap_micro_usd: input.hard_cap_micro_usd,
            has_separate_token_turn_time_budget: true,
            allow_inexact_under_hard_cap: true,
        }) != godmode_cost::PreflightBudgetDecision::Allow
        {
            return Err(OrchestratorError::BudgetPreflightRejected);
        }
        let actor = Actor::new(ActorKind::User, "orchestrator-user");
        let project = match self.store.open_project_by_path(&input.project_root)? {
            Some(project) => project,
            None => self.store.create_project(
                CreateProjectInput::new(&input.project_name, &input.project_root),
                &actor,
            )?,
        };
        let thread = self
            .store
            .create_thread(&project.id, "P0 lifecycle", &actor)?;
        let agent = self.store.create_agent(
            "P0 implementer",
            "implementer",
            "artifact://instructions/p0",
            &actor,
        )?;
        let mut task_input = CreateTaskInput::new(
            project.id.clone(),
            Some(thread.id.clone()),
            &input.task_title,
        );
        task_input.instructions = input.prompt.clone();
        task_input.budget_policy = json!({ "hardCapMicroUsd": input.hard_cap_micro_usd });
        let task = self.store.create_task(task_input, &actor)?;
        self.store.transition_task(
            &task.id,
            TaskTransitionInput::new(TaskCommand::Queue),
            &actor,
        )?;
        let (task, worker) = self.store.admit_worker(
            &task.id,
            &agent.id,
            IsolationMode::Worktree,
            Utc::now() + chrono::Duration::minutes(5),
            &actor,
        )?;
        self.store
            .transition_worker(&worker.id, WorkerCommand::Start, None, &actor)?;
        self.store
            .transition_worker(&worker.id, WorkerCommand::MarkRunning, None, &actor)?;
        self.store.transition_task(
            &task.id,
            TaskTransitionInput::new(TaskCommand::EnvironmentReady),
            &actor,
        )?;

        let turn_id = TurnId::new();
        let handle = self.store.register_new_cancellation_handle(
            godmode_types::CancellationTarget::Turn,
            turn_id.to_string(),
        )?;
        let mut turn_input = CreateTurnInput::for_task(task.id.clone(), Some(worker.id.clone()));
        turn_input.id = Some(turn_id.clone());
        turn_input.thread_id = Some(thread.id.clone());
        let turn = self.store.create_turn(turn_input, &actor)?;
        let durable_turn_id = turn.id.clone();
        self.store
            .transition_turn(&turn.id, TurnCommand::Queue, None, &actor)?;
        let mut running = self
            .runtime
            .begin_turn_with_cancellation(
                &input.provider_id,
                &input.model_id,
                vec![ChatMessage::user(input.prompt.clone())],
                durable_turn_id.clone(),
                handle,
            )
            .await?;
        self.store
            .transition_turn(&turn.id, TurnCommand::StartStreaming, None, &actor)?;

        let outcome = self
            .consume_running_turn(
                &task.id,
                &turn.id,
                &mut running,
                input.hard_cap_micro_usd,
                &input.provider_id,
                &input.model_id,
            )
            .await?;
        Ok(LifecycleResult {
            task_id: task.id,
            turn_id: turn.id,
            outcome,
        })
    }

    pub async fn consume_running_turn(
        &self,
        task_id: &TaskId,
        turn_id: &TurnId,
        running: &mut RunningTurn,
        hard_cap: Option<u64>,
        provider_id: &str,
        model_id: &str,
    ) -> OrchestratorResult<LifecycleOutcome> {
        let actor = Actor::new(ActorKind::System, "orchestrator");
        let mut causation: Option<String> = None;
        let mut input_tokens = 0_u64;
        let mut output_text_len = 0_u64;
        let mut usage_recorded = false;
        let mut final_outcome = LifecycleOutcome::Failed;
        while let Some(item) = running.stream.next().await {
            let event = item.map_err(godmode_runtime::RuntimeError::Provider)?;
            let envelope = stream_envelope(&event, task_id, causation.clone());
            causation = Some(envelope.id.clone());
            self.store.append_stream_event(envelope)?;
            match &event.payload {
                ProviderStreamPayload::MessageDelta(delta) => {
                    output_text_len += delta.text.len() as u64;
                    input_tokens = input_tokens.max(1);
                    if let Some(cap) = hard_cap {
                        let usage = godmode_cost::UsageMeter {
                            tokens: godmode_core::TokenUsage {
                                input_tokens,
                                output_tokens: output_text_len / 4,
                                cache_read_tokens: 0,
                                cache_write_tokens: 0,
                            },
                            latency: godmode_core::LatencyMetrics::default(),
                        };
                        if let Ok(quote) = calculate_for_provider_model(
                            &pricing_catalog(),
                            provider_id,
                            model_id,
                            usage,
                        ) {
                            if quote.cost.total_micro_usd >= cap
                                && !running.cancellation_handle().is_cancelled()
                            {
                                running.cancel(CancellationReason::BudgetHardCap);
                                self.request_cancellation(
                                    turn_id,
                                    CancellationReason::BudgetHardCap,
                                )?;
                            }
                        }
                    }
                }
                ProviderStreamPayload::UsageUpdate(payload) => {
                    self.record_stream_usage(
                        task_id,
                        turn_id,
                        &payload.usage,
                        provider_id,
                        model_id,
                        &mut usage_recorded,
                    )?;
                }
                ProviderStreamPayload::Completed(payload) => {
                    if let Some(usage) = &payload.usage {
                        self.record_stream_usage(
                            task_id,
                            turn_id,
                            usage,
                            provider_id,
                            model_id,
                            &mut usage_recorded,
                        )?;
                    }
                    self.store.transition_turn(
                        turn_id,
                        TurnCommand::BeginFinalizing,
                        None,
                        &actor,
                    )?;
                    self.store
                        .transition_turn(turn_id, TurnCommand::Complete, None, &actor)?;
                    final_outcome = LifecycleOutcome::Completed;
                }
                ProviderStreamPayload::Cancelled(payload) => {
                    self.store.transition_turn(
                        turn_id,
                        TurnCommand::Cancel,
                        Some(cancellation_reason_string(payload.reason)),
                        &actor,
                    )?;
                    final_outcome = LifecycleOutcome::Cancelled(payload.reason);
                }
                ProviderStreamPayload::Error(_) => {
                    self.store.transition_turn(
                        turn_id,
                        TurnCommand::Fail,
                        Some("provider stream error".to_string()),
                        &actor,
                    )?;
                    final_outcome = LifecycleOutcome::Failed;
                }
                _ => {}
            }
        }
        Ok(final_outcome)
    }

    fn record_stream_usage(
        &self,
        task_id: &TaskId,
        turn_id: &TurnId,
        usage: &godmode_types::StreamUsage,
        provider_id: &str,
        model_id: &str,
        usage_recorded: &mut bool,
    ) -> OrchestratorResult<()> {
        if *usage_recorded {
            return Ok(());
        }
        let tokens = usage.tokens.as_ref().map(|tokens| UsageTokens {
            input: tokens.input,
            output: tokens.output,
            cached_input: tokens.cached_input,
            reasoning: tokens.reasoning_output,
            additional: BTreeMap::new(),
        });
        let (cost_micro_usd, cost_status, pricing_version) = if let Some(cost) = &usage.cost {
            (
                cost.cost_micro_usd,
                cost.cost_status,
                cost.pricing_version.clone(),
            )
        } else if let Some(tokens) = &usage.tokens {
            let meter = godmode_cost::UsageMeter {
                tokens: godmode_core::TokenUsage {
                    input_tokens: tokens.input.unwrap_or(0),
                    output_tokens: tokens.output.unwrap_or(0),
                    cache_read_tokens: tokens.cached_input.unwrap_or(0),
                    cache_write_tokens: tokens.cache_write.unwrap_or(0),
                },
                latency: godmode_core::LatencyMetrics::default(),
            };
            match calculate_for_provider_model(&pricing_catalog(), provider_id, model_id, meter) {
                Ok(quote) => (
                    Some(quote.cost.total_micro_usd),
                    CostStatus::Estimated,
                    Some(quote.pricing.pricing_version),
                ),
                Err(_) => (None, CostStatus::Unknown, None),
            }
        } else {
            (None, CostStatus::Unknown, None)
        };
        let record = UsageCostRecord {
            schema_version: UsageCostRecord::VERSION,
            id: format!("usage_{turn_id}"),
            provider_account_id: None,
            provider_session_id: None,
            turn_id: Some(turn_id.to_string()),
            task_id: Some(task_id.to_string()),
            worker_id: None,
            provider: provider_id.to_string(),
            model: model_id.to_string(),
            attempt: 1,
            tokens,
            cost_micro_usd,
            cost_status,
            quota: None,
            pricing_version,
            timing: None,
            status: UsageRecordStatus::Completed,
            failure_class: None,
            idempotency_key: format!("turn:{turn_id}:attempt:1"),
            created_at: Utc::now(),
            additional: BTreeMap::new(),
        };
        self.store.record_usage(record, &Actor::system())?;
        *usage_recorded = true;
        Ok(())
    }

    pub fn request_cancellation(
        &self,
        turn_id: &TurnId,
        reason: CancellationReason,
    ) -> OrchestratorResult<()> {
        let request = CancellationRequest {
            schema_version: CancellationRequest::VERSION,
            id: format!("cancel_{turn_id}_{}", Utc::now().timestamp_millis()),
            target: godmode_types::CancellationTarget::Turn,
            target_id: turn_id.to_string(),
            token_id: None,
            reason: Some(reason),
            requested_by: Actor::system(),
            requested_at: Utc::now(),
            causation_id: None,
            correlation_id: None,
            cascade_to_children: false,
        };
        self.store.request_cancellation(request, &Actor::system())?;
        Ok(())
    }

    pub fn cancel_turn(
        &self,
        turn_id: &TurnId,
        reason: CancellationReason,
    ) -> OrchestratorResult<()> {
        self.request_cancellation(turn_id, reason)
    }

    pub fn recovery_projection(&self) -> OrchestratorResult<Vec<RecoveryProjectionItem>> {
        let events = self.store.list_events(None, 0, 100_000)?;
        let mut started: HashMap<String, bool> = HashMap::new();
        let mut terminal = HashMap::new();
        for event in events {
            if let Some(turn_id) = event.turn_id.clone() {
                match event.event_type.as_str() {
                    "task.turn.started" => {
                        started.insert(turn_id, true);
                    }
                    "task.turn.completed" | "task.turn.cancelled" => {
                        terminal.insert(turn_id, true);
                    }
                    _ => {}
                }
            }
        }
        let report = self.store.reconcile_startup_now()?;
        let _ = report;
        Ok(started
            .keys()
            .filter(|turn_id| !terminal.contains_key(*turn_id))
            .map(|turn_id| {
                let generation = self
                    .store
                    .latest_cancellation_token(godmode_types::CancellationTarget::Turn, turn_id)
                    .ok()
                    .flatten()
                    .map(|token| token.generation);
                RecoveryProjectionItem {
                    turn_id: turn_id.clone(),
                    state: RecoveryState::DecisionRequired,
                    decision:
                        "inspect-or-start-new-turn; reattach only with matching live generation"
                            .to_string(),
                    generation,
                }
            })
            .collect())
    }
}

fn stream_envelope(
    event: &ProviderStreamEvent,
    task_id: &TaskId,
    causation: Option<String>,
) -> EventEnvelope {
    let mut fields = BTreeMap::new();
    fields.insert(
        "providerStreamEvent".to_string(),
        serde_json::to_value(event).unwrap_or(Value::Null),
    );
    fields.insert("streamSequence".to_string(), json!(event.sequence));
    EventEnvelope {
        event_version: EventEnvelope::VERSION,
        id: EventId::new().to_string(),
        sequence: None,
        event_type: "provider.stream.event".to_string(),
        aggregate_type: "turn".to_string(),
        aggregate_id: event.turn_id.clone(),
        workspace_id: None,
        project_id: None,
        task_id: Some(task_id.to_string()),
        worker_id: None,
        turn_id: Some(event.turn_id.clone()),
        occurred_at: event.occurred_at,
        actor: Actor::system(),
        causation_id: causation,
        correlation_id: Some(task_id.to_string()),
        payload: EventPayload::Object(fields),
        provenance: Provenance::new(ProvenanceSource::System, false),
        sensitivity: Sensitivity::Internal,
        redaction: None,
        additional: BTreeMap::new(),
    }
}

fn cancellation_reason_string(reason: CancellationReason) -> String {
    serde_json::to_value(reason)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}
