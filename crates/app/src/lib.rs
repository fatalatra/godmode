use chrono::Utc;
use godmode_api::{
    validate_command_schema, CancelTurnCommand, CreateTaskCommand, EventsQuery, EvidenceReadQuery,
    OpenProjectCommand, ProviderDiscoveryDetail, ProviderInventoryEntry, ProviderInventoryQuery,
    ProviderInventorySnapshot, ProviderSelection, ProviderSelectionCommand, StartTurnCommand,
    TaskWorktreeQuery, UsageQuery,
};
use godmode_core::{Redactor, TaskCommand, TurnCommand, WorkerCommand};
use godmode_cost::{evaluate_preflight_budget, PreflightBudgetInput};
use godmode_git::{
    DiffInspectionOptions, EvidenceTextInput, GitEvidenceStore, GitRepository,
    ProvisionWorktreeRequest, WorktreeInspection,
};
use godmode_orchestrator::{LifecycleOutcome, OrchestratorError, TurnOrchestrator};
use godmode_providers::{
    MockProvider, ModelDescriptor, OllamaProvider, ProviderError, ProviderRegistry,
};
use godmode_runtime::{RunningTurn, TurnRuntime};
use godmode_store::{
    CreateProjectInput, CreateTaskInput, CreateTurnInput, ProjectStateSnapshot, RecoveryReport,
    SqliteStore, StoreError, TaskTransitionInput,
};
use godmode_types::{
    Actor, ActorKind, CancellationRequest, CancellationTarget, CostStatus, ErrorEnvelope,
    ErrorKind, EventEnvelope, EvidenceKind, IsolationMode, ProjectId, ProviderHealthStatus, TaskId,
    TaskStatus, TaskWorkerStateSnapshot, TurnId, UsageCostRecord,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::broadcast;

pub const ARCHITECTURE_ROLE: &str = "application composition root";
pub const API_CONTRACT_VERSION: u8 = godmode_api::CONTRACT_VERSION;
pub const STORE_CONTRACT_VERSION: u8 = godmode_store::CONTRACT_VERSION;
pub const ORCHESTRATOR_CONTRACT_VERSION: u8 = godmode_orchestrator::CONTRACT_VERSION;
pub const TYPE_CONTRACT_VERSION: u8 = godmode_types::EventEnvelope::VERSION;
pub const DOMAIN_EVENT_TOPIC: &str = "godmode-domain-event";

#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Orchestrator(#[from] OrchestratorError),
    #[error(transparent)]
    Runtime(#[from] godmode_runtime::RuntimeError),
    #[error(transparent)]
    Git(#[from] godmode_git::GitError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("I/O error during {operation}: {source}")]
    Io {
        operation: &'static str,
        source: std::io::Error,
    },
    #[error("validation failed: {0}")]
    Validation(String),
    #[error("preflight budget rejected the turn before provider dispatch")]
    BudgetPreflightRejected,
    #[error("task `{0}` already has an active turn")]
    ActiveTurnExists(String),
    #[error("task `{0}` cannot accept a new turn from its current state")]
    TaskNotRunnable(String),
    #[error("task `{0}` has no bound worktree")]
    MissingWorktree(String),
    #[error("selected provider model `{provider}/{model}` is not currently usable: {detail}")]
    ProviderSelectionUnavailable {
        provider: String,
        model: String,
        detail: String,
    },
}

impl AppError {
    fn io(operation: &'static str, source: std::io::Error) -> Self {
        Self::Io { operation, source }
    }

    fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }
}

impl From<AppError> for ErrorEnvelope {
    fn from(error: AppError) -> Self {
        let (code, kind, retryable) = match &error {
            AppError::Store(_) => ("store-error", ErrorKind::Storage, true),
            AppError::Orchestrator(OrchestratorError::BudgetPreflightRejected)
            | AppError::BudgetPreflightRejected => {
                ("budget-exceeded", ErrorKind::Orchestration, false)
            }
            AppError::Orchestrator(_) => ("orchestration-error", ErrorKind::Orchestration, true),
            AppError::Runtime(_) => ("provider-runtime-error", ErrorKind::Provider, true),
            AppError::Git(_) => ("git-error", ErrorKind::Git, false),
            AppError::Json(_) => ("serialization-error", ErrorKind::Internal, false),
            AppError::Io { .. } => ("local-io-error", ErrorKind::Runtime, false),
            AppError::Validation(_) => ("invalid-command", ErrorKind::Validation, false),
            AppError::ActiveTurnExists(_) => {
                ("active-turn-exists", ErrorKind::Orchestration, false)
            }
            AppError::TaskNotRunnable(_) => ("task-not-runnable", ErrorKind::Orchestration, false),
            AppError::MissingWorktree(_) => ("missing-worktree", ErrorKind::Git, false),
            AppError::ProviderSelectionUnavailable { .. } => {
                ("provider-selection-unavailable", ErrorKind::Provider, true)
            }
        };
        let mut envelope = ErrorEnvelope::new(code, kind, error.to_string(), retryable);
        envelope.next_safe_action = Some(
            match code {
                "budget-exceeded" => "raise the cap or start a cheaper/new turn explicitly",
                "active-turn-exists" => {
                    "wait for the active turn or cancel it before starting another"
                }
                "task-not-runnable" => {
                    "inspect recovery/status evidence before retrying as a new task or turn"
                }
                "git-error" => {
                    "inspect the repository/worktree state; no destructive cleanup was attempted"
                }
                _ => "inspect the persisted event and recovery state before retrying",
            }
            .to_string(),
        );
        envelope
    }
}

pub type AppResult<T> = Result<T, AppError>;

#[derive(Clone)]
pub struct GodmodeApp {
    inner: Arc<AppInner>,
}

struct AppInner {
    orchestrator: TurnOrchestrator,
    event_tx: broadcast::Sender<EventEnvelope>,
    last_published_sequence: Mutex<u64>,
    evidence_root: PathBuf,
    startup_recovery: RecoveryReport,
}

struct PreparedTurn {
    task_id: TaskId,
    turn_id: TurnId,
    turn: godmode_store::TurnRecord,
    prompt: String,
    provider_id: String,
    model_id: String,
    hard_cap_micro_usd: Option<u64>,
    cancellation: godmode_core::CancellationHandle,
}

impl GodmodeApp {
    pub fn open(
        database_path: impl AsRef<Path>,
        evidence_root: impl AsRef<Path>,
        provider_registry: ProviderRegistry,
    ) -> AppResult<Self> {
        let evidence_root = evidence_root.as_ref().to_path_buf();
        std::fs::create_dir_all(&evidence_root)
            .map_err(|source| AppError::io("create evidence root", source))?;
        let orchestrator =
            TurnOrchestrator::open(database_path, TurnRuntime::new(Arc::new(provider_registry)))?;
        let startup_recovery = orchestrator.store().reconcile_startup_now()?;
        let (event_tx, _) = broadcast::channel(1024);
        let app = Self {
            inner: Arc::new(AppInner {
                orchestrator,
                event_tx,
                last_published_sequence: Mutex::new(0),
                evidence_root,
                startup_recovery,
            }),
        };
        app.publish_new_events()?;
        Ok(app)
    }

    pub fn in_memory(
        evidence_root: impl AsRef<Path>,
        provider_registry: ProviderRegistry,
    ) -> AppResult<Self> {
        let evidence_root = evidence_root.as_ref().to_path_buf();
        std::fs::create_dir_all(&evidence_root)
            .map_err(|source| AppError::io("create evidence root", source))?;
        let orchestrator = TurnOrchestrator::new(
            SqliteStore::in_memory()?,
            TurnRuntime::new(Arc::new(provider_registry)),
        );
        let startup_recovery = orchestrator.store().reconcile_startup_now()?;
        let (event_tx, _) = broadcast::channel(1024);
        let app = Self {
            inner: Arc::new(AppInner {
                orchestrator,
                event_tx,
                last_published_sequence: Mutex::new(0),
                evidence_root,
                startup_recovery,
            }),
        };
        app.publish_new_events()?;
        Ok(app)
    }

    pub fn store(&self) -> &SqliteStore {
        self.inner.orchestrator.store()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<EventEnvelope> {
        self.inner.event_tx.subscribe()
    }

    pub fn startup_recovery(&self) -> RecoveryReport {
        self.inner.startup_recovery.clone()
    }

    pub fn provider_models(&self) -> Vec<ModelDescriptor> {
        self.inner.orchestrator.runtime().registry().models()
    }

    pub fn publish_new_events(&self) -> Result<(), StoreError> {
        loop {
            let after = *self
                .inner
                .last_published_sequence
                .lock()
                .map_err(|_| StoreError::PoisonedLock)?;
            let events = self.store().list_events(None, after, 512)?;
            if events.is_empty() {
                return Ok(());
            }
            let count = events.len();
            let mut newest = after;
            for event in events {
                if let Some(sequence) = event.sequence {
                    newest = newest.max(sequence);
                }
                let _ = self.inner.event_tx.send(event);
            }
            *self
                .inner
                .last_published_sequence
                .lock()
                .map_err(|_| StoreError::PoisonedLock)? = newest;
            if count < 512 {
                return Ok(());
            }
        }
    }

    /// Probe provider inventory live. Discovery results are intentionally not
    /// persisted as readiness truth; only the user's selection is durable.
    pub async fn provider_inventory(
        &self,
        query: ProviderInventoryQuery,
    ) -> AppResult<ProviderInventorySnapshot> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let selection = query
            .project_id
            .as_deref()
            .map(|project_id| {
                self.store()
                    .get_project(&ProjectId::from_string(project_id))
            })
            .transpose()?
            .and_then(|project| provider_selection_from_settings(&project.settings));
        let registry = self.inner.orchestrator.runtime().registry();
        let mut entries = Vec::new();
        for provider in registry.providers() {
            let started = std::time::Instant::now();
            let provider_id = provider.id().to_string();
            let display_name = provider.descriptor().display_name.clone();
            let endpoint = provider.endpoint();
            let probed = provider.list_models().await;
            let (health, discovery_detail, models) = match probed {
                Ok(models) if models.is_empty() => (
                    health_report(
                        ProviderHealthStatus::Degraded,
                        started,
                        "provider is reachable but reports no usable models",
                        no_models_remediation(&provider_id),
                        Some(0),
                    ),
                    ProviderDiscoveryDetail::NoUsableModels,
                    models,
                ),
                Ok(models) => {
                    let live = models
                        .iter()
                        .any(|model| model.source == godmode_providers::ModelInfoSource::LiveApi);
                    (
                        health_report(
                            ProviderHealthStatus::Healthy,
                            started,
                            if live {
                                "live model discovery succeeded"
                            } else {
                                "static provider inventory is available"
                            },
                            None,
                            Some(models.len() as u64),
                        ),
                        if live {
                            ProviderDiscoveryDetail::ModelsReady
                        } else {
                            ProviderDiscoveryDetail::StaticInventory
                        },
                        models,
                    )
                }
                Err(error) => {
                    let detail = discovery_detail_for_error(&error);
                    (
                        health_report(
                            health_status_for_provider_error(&error),
                            started,
                            &error.to_string(),
                            remediation_for_error(&provider_id, detail),
                            None,
                        ),
                        detail,
                        Vec::new(),
                    )
                }
            };
            let selected_model_id = selection
                .as_ref()
                .filter(|selected| selected.provider_id == provider_id)
                .map(|selected| selected.model_id.clone());
            entries.push(ProviderInventoryEntry {
                provider_id,
                display_name,
                endpoint,
                health,
                discovery_detail,
                models,
                selected_model_id,
            });
        }
        Ok(ProviderInventorySnapshot {
            schema_version: godmode_api::COMMAND_SCHEMA_VERSION,
            generated_at: Utc::now(),
            selection,
            entries,
        })
    }

    /// Persist the explicit project-level provider/model selection after a fresh
    /// usability probe. Restart hydration reads this selection but never treats it
    /// as proof that the provider is still reachable.
    pub async fn select_provider_model(
        &self,
        command: ProviderSelectionCommand,
    ) -> AppResult<ProviderInventorySnapshot> {
        validate_command_schema(command.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let project_id = ProjectId::from_string(command.project_id.clone());
        let registry = self.inner.orchestrator.runtime().registry();
        let provider = registry
            .provider(&command.provider_id)
            .map_err(|error| provider_selection_error(&command, error.to_string()))?;
        let models = provider
            .list_models()
            .await
            .map_err(|error| provider_selection_error(&command, error.to_string()))?;
        if models.is_empty() {
            return Err(provider_selection_error(
                &command,
                "provider is reachable but reports no usable models",
            ));
        }
        if !models
            .iter()
            .any(|model| model.model_id == command.model_id)
        {
            return Err(provider_selection_error(
                &command,
                "model is absent from the freshly probed inventory",
            ));
        }

        let actor = Actor::new(ActorKind::User, "local-user");
        let project = self.store().get_project(&project_id)?;
        let mut settings = project.settings.clone();
        if !settings.is_object() {
            settings = json!({});
        }
        let selection = ProviderSelection {
            provider_id: command.provider_id.clone(),
            model_id: command.model_id.clone(),
            updated_at: Utc::now(),
        };
        settings["providerSelection"] = serde_json::to_value(&selection)?;
        self.store()
            .update_project_settings(&project_id, settings, &actor)?;
        self.publish_new_events()?;
        self.provider_inventory(ProviderInventoryQuery::for_project(command.project_id))
            .await
    }

    pub fn open_project(&self, command: OpenProjectCommand) -> AppResult<ProjectStateSnapshot> {
        validate_command_schema(command.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let root = match command.root_path.as_deref() {
            Some(path) if !path.trim().is_empty() => PathBuf::from(path),
            _ => std::env::current_dir()
                .map_err(|source| AppError::io("resolve current project directory", source))?,
        };
        let root = std::fs::canonicalize(&root)
            .map_err(|source| AppError::io("canonicalize project root", source))?;
        let root_text = root.to_string_lossy().into_owned();
        let actor = Actor::new(ActorKind::User, "local-user");
        let project = match self.store().open_project_by_path(&root_text)? {
            Some(project) => project,
            None => {
                let name = command.name.clone().unwrap_or_else(|| {
                    root.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "local project".to_string())
                });
                self.store()
                    .create_project(CreateProjectInput::new(name, root_text.clone()), &actor)?
            }
        };
        self.publish_new_events()?;
        Ok(self.store().project_state_snapshot(&project.id)?)
    }

    pub fn create_task(&self, command: CreateTaskCommand) -> AppResult<TaskWorkerStateSnapshot> {
        validate_command_schema(command.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        if command.title.trim().is_empty() {
            return Err(AppError::validation("task title must not be empty"));
        }
        let project_id = ProjectId::from_string(command.project_id);
        let actor = Actor::new(ActorKind::User, "local-user");
        let thread = self
            .store()
            .create_thread(&project_id, command.title.clone(), &actor)?;
        let mut input = CreateTaskInput::new(project_id, Some(thread.id), command.title.clone());
        input.instructions = command.instructions;
        input.isolation_mode = command.isolation_mode.unwrap_or(IsolationMode::Worktree);
        input.budget_policy = json!({
            "hardCapMicroUsd": command.hard_cap_micro_usd,
            "softCapMicroUsd": command.soft_cap_micro_usd,
        });
        let task = self.store().create_task(input, &actor)?;
        self.publish_new_events()?;
        Ok(self.store().task_snapshot(&task.id)?)
    }

    pub async fn start_turn(
        &self,
        command: StartTurnCommand,
    ) -> AppResult<godmode_store::TurnRecord> {
        let prepared = self.prepare_turn(command)?;
        let turn = prepared.turn.clone();
        let app = self.clone();
        tokio::spawn(async move {
            let _ = app.execute_prepared_turn(prepared).await;
        });
        self.publish_new_events()?;
        Ok(turn)
    }

    pub async fn run_turn_and_wait(
        &self,
        command: StartTurnCommand,
    ) -> AppResult<LifecycleOutcome> {
        let prepared = self.prepare_turn(command)?;
        let turn_id = prepared.turn_id.clone();
        let outcome = self.execute_prepared_turn(prepared).await?;
        let _ = turn_id;
        Ok(outcome)
    }

    fn prepare_turn(&self, command: StartTurnCommand) -> AppResult<PreparedTurn> {
        validate_command_schema(command.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        if command.prompt.trim().is_empty() {
            return Err(AppError::validation("prompt must not be empty"));
        }
        if evaluate_preflight_budget(PreflightBudgetInput {
            cost_status: CostStatus::Estimated,
            estimated_cost_micro_usd: Some(command.preflight_estimate_micro_usd),
            hard_cap_micro_usd: command.hard_cap_micro_usd,
            has_separate_token_turn_time_budget: true,
            allow_inexact_under_hard_cap: true,
        }) != godmode_cost::PreflightBudgetDecision::Allow
        {
            return Err(AppError::BudgetPreflightRejected);
        }
        let task_id = TaskId::from_string(command.task_id);
        let snapshot = self.store().task_snapshot(&task_id)?;
        if let Some(active) = snapshot.active_turn {
            if !active.status.is_terminal() {
                return Err(AppError::ActiveTurnExists(task_id.to_string()));
            }
        }
        let actor = Actor::new(ActorKind::User, "local-user");
        let mut task = self.store().get_task(&task_id)?;
        if task.status.is_terminal() {
            return Err(AppError::TaskNotRunnable(task_id.to_string()));
        }
        match task.status {
            TaskStatus::Draft => {
                task = self.store().transition_task(
                    &task_id,
                    TaskTransitionInput::new(TaskCommand::Queue),
                    &actor,
                )?;
            }
            TaskStatus::Queued | TaskStatus::Running => {}
            _ => return Err(AppError::TaskNotRunnable(task_id.to_string())),
        }

        let worker = if task.status == TaskStatus::Queued {
            let agent = self.store().create_agent(
                "P0 implementer",
                "implementer",
                "artifact://instructions/p0",
                &actor,
            )?;
            let (admitted_task, worker) = self.store().admit_worker(
                &task_id,
                &agent.id,
                task.isolation_mode,
                Utc::now() + chrono::Duration::minutes(15),
                &actor,
            )?;
            task = admitted_task;
            self.store()
                .transition_worker(&worker.id, WorkerCommand::Start, None, &actor)?;
            if let Err(error) = self.provision_and_bind_worktree(&task, &actor) {
                let _ = self.store().transition_worker(
                    &worker.id,
                    WorkerCommand::Stop,
                    Some("worktree provisioning failed".to_string()),
                    &actor,
                );
                let _ = self.store().transition_worker(
                    &worker.id,
                    WorkerCommand::MarkFailed,
                    Some(format!("worktree provisioning failed: {error}")),
                    &actor,
                );
                let _ = self.store().transition_task(
                    &task_id,
                    TaskTransitionInput::new(TaskCommand::Fail)
                        .with_reason(format!("worktree provisioning failed: {error}")),
                    &actor,
                );
                let _ = self.publish_new_events();
                return Err(error);
            }
            self.store()
                .transition_worker(&worker.id, WorkerCommand::MarkRunning, None, &actor)?;
            self.store().transition_task(
                &task_id,
                TaskTransitionInput::new(TaskCommand::EnvironmentReady),
                &actor,
            )?;
            worker
        } else {
            let worker_id = task
                .active_worker_id
                .clone()
                .ok_or_else(|| AppError::TaskNotRunnable(task_id.to_string()))?;
            let worker = self.store().get_worker(&worker_id)?;
            if task.worktree_id.is_none() && task.isolation_mode == IsolationMode::Worktree {
                self.provision_and_bind_worktree(&task, &actor)?;
            }
            worker
        };

        let turn_id = TurnId::new();
        let cancellation = self
            .store()
            .register_new_cancellation_handle(CancellationTarget::Turn, turn_id.to_string())?;
        let mut turn_input = CreateTurnInput::for_task(task_id.clone(), Some(worker.id.clone()));
        turn_input.id = Some(turn_id.clone());
        turn_input.thread_id = task.thread_id.clone();
        let turn = self.store().create_turn(turn_input, &actor)?;
        self.store()
            .transition_turn(&turn.id, TurnCommand::Queue, None, &actor)?;
        let input_artifact_id =
            self.persist_prompt_evidence(&task, worker.id.as_str(), &turn_id, &command.prompt)?;
        let turn = self
            .store()
            .link_turn_input_artifact(&turn.id, &input_artifact_id, &actor)?;
        self.publish_new_events()?;
        Ok(PreparedTurn {
            task_id,
            turn_id,
            turn,
            prompt: command.prompt,
            provider_id: command.provider_id,
            model_id: command.model_id,
            hard_cap_micro_usd: command.hard_cap_micro_usd,
            cancellation,
        })
    }

    async fn execute_prepared_turn(&self, prepared: PreparedTurn) -> AppResult<LifecycleOutcome> {
        let result = self.execute_prepared_turn_inner(&prepared).await;
        if let Err(error) = &result {
            let actor = Actor::system();
            let current = self.store().get_turn(&prepared.turn_id);
            if let Ok(current) = current {
                if !current.status.is_terminal() {
                    let _ = self.store().transition_turn(
                        &prepared.turn_id,
                        TurnCommand::Fail,
                        Some(format!("turn execution failed: {error}")),
                        &actor,
                    );
                }
            }
            let _ = self.publish_new_events();
        }
        result
    }

    async fn execute_prepared_turn_inner(
        &self,
        prepared: &PreparedTurn,
    ) -> AppResult<LifecycleOutcome> {
        let mut running: RunningTurn = self
            .inner
            .orchestrator
            .runtime()
            .begin_turn_with_cancellation(
                &prepared.provider_id,
                &prepared.model_id,
                vec![godmode_providers::ChatMessage::user(
                    prepared.prompt.clone(),
                )],
                prepared.turn_id.clone(),
                prepared.cancellation.clone(),
            )
            .await?;
        self.store().transition_turn(
            &prepared.turn_id,
            TurnCommand::StartStreaming,
            None,
            &Actor::system(),
        )?;
        self.publish_new_events()?;
        let outcome = self
            .inner
            .orchestrator
            .consume_running_turn(
                &prepared.task_id,
                &prepared.turn_id,
                &mut running,
                prepared.hard_cap_micro_usd,
                &prepared.provider_id,
                &prepared.model_id,
            )
            .await?;
        self.capture_worktree_evidence(&prepared.task_id, Some(&prepared.turn_id))?;
        self.publish_new_events()?;
        Ok(outcome)
    }

    fn persist_prompt_evidence(
        &self,
        task: &godmode_store::TaskRecord,
        worker_id: &str,
        turn_id: &TurnId,
        prompt: &str,
    ) -> AppResult<String> {
        let evidence_store = GitEvidenceStore::new(self.inner.evidence_root.join("git"));
        let redactor = Redactor::new();
        let mut evidence = evidence_store.persist_text(EvidenceTextInput {
            kind: EvidenceKind::Transcript,
            title: Some("turn input prompt"),
            task_id: Some(task.id.as_str()),
            media_type: "text/plain",
            text: prompt,
            output_truncated: false,
            redactor: &redactor,
        })?;
        evidence.turn_id = Some(turn_id.to_string());
        evidence.worker_id = Some(worker_id.to_string());
        let attached =
            self.store()
                .attach_evidence(&task.project_id, evidence, &Actor::system())?;
        Ok(attached.artifact_id)
    }

    fn provision_and_bind_worktree(
        &self,
        task: &godmode_store::TaskRecord,
        actor: &Actor,
    ) -> AppResult<()> {
        if task.isolation_mode != IsolationMode::Worktree || task.worktree_id.is_some() {
            return Ok(());
        }
        let project = self.store().get_project(&task.project_id)?;
        let repository = GitRepository::discover(&project.root_path)?;
        let evidence = GitEvidenceStore::new(self.inner.evidence_root.join("git"));
        let manager = repository
            .default_worktree_manager()?
            .with_evidence_store(evidence);
        let provisioned =
            manager.provision(ProvisionWorktreeRequest::new(task.id.to_string(), "HEAD"))?;
        manager.create_checkpoint(
            &provisioned.record.path,
            task.id.as_str(),
            godmode_git::CheckpointOptions::default(),
        )?;
        self.store().bind_worktree(
            &task.id,
            provisioned.record.path.to_string_lossy().into_owned(),
            provisioned.record.branch,
            provisioned.record.base_revision,
            actor,
        )?;
        Ok(())
    }

    pub fn capture_worktree_evidence(
        &self,
        task_id: &TaskId,
        turn_id: Option<&TurnId>,
    ) -> AppResult<Option<WorktreeInspection>> {
        let snapshot = self.store().task_snapshot(task_id)?;
        let Some(worktree) = snapshot.task.worktree else {
            return Ok(None);
        };
        let task = self.store().get_task(task_id)?;
        let project = self.store().get_project(&task.project_id)?;
        let repository = GitRepository::discover(&project.root_path)?;
        let git_evidence = GitEvidenceStore::new(self.inner.evidence_root.join("git"));
        let manager = repository
            .default_worktree_manager()?
            .with_evidence_store(git_evidence.clone());
        let inspection = manager.inspect_worktree(
            &worktree.path,
            &worktree.base_revision,
            DiffInspectionOptions::default(),
        )?;
        let actor = Actor::system();
        if let Some(mut evidence) = inspection.diff.patch_evidence.clone() {
            evidence.turn_id = turn_id.map(ToString::to_string);
            evidence.worker_id = snapshot.worker.as_ref().map(|worker| worker.id.clone());
            self.store()
                .attach_evidence(&project.id, evidence, &actor)?;
        }
        let redactor = Redactor::new();
        let status_text = serde_json::to_string_pretty(&inspection.status)?;
        let mut status_evidence = git_evidence.persist_text(EvidenceTextInput {
            kind: EvidenceKind::Diagnostic,
            title: Some("git worktree status"),
            task_id: Some(task_id.as_str()),
            media_type: "application/json",
            text: &status_text,
            output_truncated: inspection.status.status_truncated,
            redactor: &redactor,
        })?;
        status_evidence.turn_id = turn_id.map(ToString::to_string);
        status_evidence.worker_id = snapshot.worker.as_ref().map(|worker| worker.id.clone());
        self.store()
            .attach_evidence(&project.id, status_evidence, &actor)?;
        Ok(Some(inspection))
    }

    pub fn inspect_task_worktree(
        &self,
        query: TaskWorktreeQuery,
    ) -> AppResult<Option<WorktreeInspection>> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let task_id = TaskId::from_string(query.task_id);
        let snapshot = self.store().task_snapshot(&task_id)?;
        let Some(worktree) = snapshot.task.worktree else {
            return Ok(None);
        };
        let task = self.store().get_task(&task_id)?;
        let project = self.store().get_project(&task.project_id)?;
        let repository = GitRepository::discover(&project.root_path)?;
        let manager = repository.default_worktree_manager()?;
        Ok(Some(manager.inspect_worktree(
            &worktree.path,
            &worktree.base_revision,
            DiffInspectionOptions::default(),
        )?))
    }

    pub fn cancel_turn(
        &self,
        command: CancelTurnCommand,
    ) -> AppResult<godmode_store::CancellationOutcome> {
        validate_command_schema(command.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let turn_id = TurnId::from_string(command.turn_id);
        let actor = Actor::new(ActorKind::User, "local-user");
        let outcome = self.store().request_cancellation(
            CancellationRequest {
                schema_version: CancellationRequest::VERSION,
                id: format!("cancel_{turn_id}_{}", Utc::now().timestamp_millis()),
                target: CancellationTarget::Turn,
                target_id: turn_id.to_string(),
                token_id: None,
                reason: Some(command.reason),
                requested_by: actor.clone(),
                requested_at: Utc::now(),
                causation_id: None,
                correlation_id: None,
                cascade_to_children: false,
            },
            &actor,
        )?;
        self.publish_new_events()?;
        Ok(outcome)
    }

    pub fn project_snapshot(&self, project_id: &str) -> AppResult<ProjectStateSnapshot> {
        Ok(self
            .store()
            .project_state_snapshot(&ProjectId::from_string(project_id))?)
    }

    pub fn task_snapshot(&self, task_id: &str) -> AppResult<TaskWorkerStateSnapshot> {
        Ok(self.store().task_snapshot(&TaskId::from_string(task_id))?)
    }

    pub fn list_events(&self, query: EventsQuery) -> AppResult<Vec<EventEnvelope>> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let project_id = query.project_id.map(ProjectId::from_string);
        Ok(self.store().list_events(
            project_id.as_ref(),
            query.after_sequence,
            query.limit.min(4096),
        )?)
    }

    pub fn list_task_evidence(
        &self,
        query: TaskWorktreeQuery,
    ) -> AppResult<Vec<godmode_types::EvidenceReference>> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        Ok(self
            .store()
            .list_evidence_for_task(&TaskId::from_string(query.task_id))?)
    }

    /// Read a redacted text artifact owned by this application's evidence root.
    /// The path containment check prevents evidence references from becoming an
    /// arbitrary local-file read primitive.
    pub fn read_evidence_text(&self, query: EvidenceReadQuery) -> AppResult<String> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        let evidence = self.store().get_evidence(&query.evidence_id)?;
        let path = evidence
            .locator
            .path
            .ok_or_else(|| AppError::validation("evidence reference has no local path"))?;
        let path = std::fs::canonicalize(PathBuf::from(path))
            .map_err(|source| AppError::io("canonicalize evidence artifact", source))?;
        let root = std::fs::canonicalize(&self.inner.evidence_root)
            .map_err(|source| AppError::io("canonicalize evidence root", source))?;
        if !path.starts_with(root) {
            return Err(AppError::validation(
                "evidence artifact escapes the configured evidence root",
            ));
        }
        const MAX_TEXT_BYTES: usize = 256 * 1024;
        let bytes = std::fs::read(&path)
            .map_err(|source| AppError::io("read evidence artifact", source))?;
        let bytes = if bytes.len() > MAX_TEXT_BYTES {
            &bytes[..MAX_TEXT_BYTES]
        } else {
            &bytes[..]
        };
        String::from_utf8(bytes.to_vec())
            .map_err(|_| AppError::validation("evidence artifact is not valid UTF-8 text"))
    }

    pub fn list_usage(&self, query: UsageQuery) -> AppResult<Vec<UsageCostRecord>> {
        validate_command_schema(query.schema_version)
            .map_err(|error| AppError::validation(error.message))?;
        self.store()
            .list_usage_records(
                &ProjectId::from_string(query.project_id),
                query.task_id.as_deref(),
            )
            .map_err(Into::into)
    }
}

fn provider_selection_from_settings(settings: &serde_json::Value) -> Option<ProviderSelection> {
    settings
        .get("providerSelection")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
}

fn health_report(
    status: ProviderHealthStatus,
    started: std::time::Instant,
    message: &str,
    remediation: Option<Vec<String>>,
    model_count: Option<u64>,
) -> godmode_providers::HealthReport {
    godmode_providers::HealthReport {
        status,
        latency_ms: Some(started.elapsed().as_millis() as u64),
        message: Some(message.to_string()),
        remediation,
        model_count,
        checked_at: Utc::now(),
    }
}

fn discovery_detail_for_error(error: &ProviderError) -> ProviderDiscoveryDetail {
    match error {
        ProviderError::EndpointUnreachable { .. }
        | ProviderError::Timeout { .. }
        | ProviderError::Transport(_) => ProviderDiscoveryDetail::EndpointUnreachable,
        ProviderError::ProtocolViolation { .. } | ProviderError::MalformedStream { .. } => {
            ProviderDiscoveryDetail::MalformedResponse
        }
        _ => ProviderDiscoveryDetail::ErrorResponse,
    }
}

fn health_status_for_provider_error(error: &ProviderError) -> ProviderHealthStatus {
    match error {
        ProviderError::AuthInvalid { .. } | ProviderError::PermissionDenied { .. } => {
            ProviderHealthStatus::Unauthorized
        }
        ProviderError::RateLimited { .. } => ProviderHealthStatus::RateLimited,
        ProviderError::EndpointUnreachable { .. }
        | ProviderError::Timeout { .. }
        | ProviderError::Transport(_) => ProviderHealthStatus::Offline,
        _ => ProviderHealthStatus::Degraded,
    }
}

fn no_models_remediation(provider_id: &str) -> Option<Vec<String>> {
    if provider_id == "ollama" {
        Some(vec![
            "install a model with `ollama pull <model>` and refresh provider inventory".to_string(),
        ])
    } else {
        Some(vec![
            "configure at least one usable provider model".to_string()
        ])
    }
}

fn remediation_for_error(
    provider_id: &str,
    detail: ProviderDiscoveryDetail,
) -> Option<Vec<String>> {
    match (provider_id, detail) {
        ("ollama", ProviderDiscoveryDetail::EndpointUnreachable) => Some(vec![
            "install or start Ollama, then refresh provider inventory".to_string(),
            "the default endpoint is http://127.0.0.1:11434; override it with GODMODE_OLLAMA_BASE_URL when needed".to_string(),
        ]),
        (_, ProviderDiscoveryDetail::EndpointUnreachable) => Some(vec![
            "start the provider endpoint or correct its configured base URL".to_string(),
        ]),
        (_, ProviderDiscoveryDetail::MalformedResponse) => Some(vec![
            "upgrade or repair the provider server; its discovery response was not valid".to_string(),
        ]),
        (_, ProviderDiscoveryDetail::ErrorResponse) => Some(vec![
            "inspect the provider server error response, then refresh provider inventory".to_string(),
        ]),
        _ => None,
    }
}

fn provider_selection_error(
    command: &ProviderSelectionCommand,
    detail: impl Into<String>,
) -> AppError {
    AppError::ProviderSelectionUnavailable {
        provider: command.provider_id.clone(),
        model: command.model_id.clone(),
        detail: detail.into(),
    }
}

pub const OLLAMA_BASE_URL_ENV: &str = "GODMODE_OLLAMA_BASE_URL";

pub fn provider_registry_with_ollama(
    ollama_base_url: Option<&str>,
    include_mock_fixture: bool,
) -> ProviderRegistry {
    let mut registry = ProviderRegistry::new();
    registry
        .register(Arc::new(
            OllamaProvider::new(
                ollama_base_url.unwrap_or(godmode_providers::DEFAULT_OLLAMA_BASE_URL),
                godmode_providers::HttpClientConfig::default(),
            )
            .expect("default Ollama endpoint must be valid"),
        ))
        .expect("default registry registers ollama once");
    if include_mock_fixture {
        registry
            .register(Arc::new(MockProvider::new(
                "mock",
                Duration::from_millis(20),
            )))
            .expect("default registry registers mock once");
    }
    registry
}

/// The real local provider is always registered. The mock fixture is explicit
/// development/test machinery and is absent unless GODMODE_ENABLE_MOCK_PROVIDER
/// is truthy; there is no silent production fallback.
pub fn default_provider_registry() -> ProviderRegistry {
    let ollama_base_url = std::env::var(OLLAMA_BASE_URL_ENV).ok();
    let include_mock = std::env::var("GODMODE_ENABLE_MOCK_PROVIDER")
        .map(|value| matches!(value.as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    provider_registry_with_ollama(ollama_base_url.as_deref(), include_mock)
}

/// Composition-root handle for the first local backend slice. Tauri commands
/// should receive this object (or the inner store) rather than opening ad-hoc
/// SQLite connections. Startup recovery is explicit in the stored report and
/// is performed once when the composed application opens.
pub struct BackendServices {
    store: SqliteStore,
}

impl BackendServices {
    pub fn open(database_path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Ok(Self {
            store: SqliteStore::open(database_path)?,
        })
    }

    pub fn in_memory() -> Result<Self, StoreError> {
        Ok(Self {
            store: SqliteStore::in_memory()?,
        })
    }

    pub fn store(&self) -> &SqliteStore {
        &self.store
    }

    pub fn reconcile_startup(&self) -> Result<RecoveryReport, StoreError> {
        self.store.reconcile_startup_now()
    }

    pub fn open_turn_pipeline(
        database_path: impl AsRef<Path>,
        provider_registry: ProviderRegistry,
    ) -> Result<TurnOrchestrator, StoreError> {
        TurnOrchestrator::open(database_path, TurnRuntime::new(Arc::new(provider_registry)))
    }
}
