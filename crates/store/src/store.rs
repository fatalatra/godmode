use crate::error::{StoreError, StoreResult};
use crate::journal::{
    append_event, append_fact, audit_fact, enum_string, envelope, object_payload,
};
use crate::migrations::{migrate, LATEST_SCHEMA_VERSION};
use crate::records::*;
use crate::time::{from_millis, opt_to_millis, to_millis};
use chrono::{DateTime, Utc};
use godmode_core::{
    compute_entry_hash, turn_transition, worker_transition, CancellationHandle, TaskCommand,
    TurnCommand, WorkerCommand,
};
use godmode_types::{
    ActiveTurnSnapshot, Actor, ArtifactRecordedPayload, AuditEvent, BudgetSnapshot,
    CancellationReason, CancellationRequest, CancellationRequestedPayload, CancellationTarget,
    CancellationTokenRef, CancellationTokenState, CostStatus, EventEnvelope, EventPayload,
    EvidenceReference, IsolationMode, ProjectId, ProviderAccountId, ProviderSessionId,
    RecoverySnapshot, RecoveryState, TaskBlockedReason, TaskId, TaskSnapshot, TaskStatus,
    TaskStatusChangedPayload, TaskWorkerStateSnapshot, ThreadId, TurnCancellationSnapshot, TurnId,
    TurnLifecyclePayload, TurnStatus, UsageCostRecord, UsageRecordedPayload, WorkerId,
    WorkerSnapshot, WorkerStatus, WorkerStatusChangedPayload, WorktreeSnapshot,
    SECRET_REFERENCE_PREFIX,
};
use rusqlite::{
    params, params_from_iter, types::Value as SqlValue, Connection, OpenFlags, OptionalExtension,
    Params, Transaction, TransactionBehavior,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const CONTRACT_VERSION: u8 = EventEnvelope::VERSION;
pub const STORE_SCHEMA_VERSION: u64 = LATEST_SCHEMA_VERSION;
pub const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreOptions {
    pub busy_timeout: Duration,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            busy_timeout: DEFAULT_BUSY_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateProjectInput {
    pub name: String,
    pub root_path: String,
    pub default_branch: String,
    pub settings: Value,
}

impl CreateProjectInput {
    pub fn new(name: impl Into<String>, root_path: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            root_path: root_path.into(),
            default_branch: "main".to_string(),
            settings: json!({}),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateTaskInput {
    pub project_id: ProjectId,
    pub thread_id: Option<ThreadId>,
    pub title: String,
    pub instructions: String,
    pub isolation_mode: IsolationMode,
    pub priority: i64,
    pub review_policy: Value,
    pub budget_policy: Value,
}

impl CreateTaskInput {
    pub fn new(
        project_id: ProjectId,
        thread_id: Option<ThreadId>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            project_id,
            thread_id,
            title: title.into(),
            instructions: String::new(),
            isolation_mode: IsolationMode::Worktree,
            priority: 0,
            review_policy: json!({}),
            budget_policy: json!({}),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskTransitionInput {
    pub command: TaskCommand,
    pub reason: Option<String>,
    pub blocked_reason: Option<TaskBlockedReason>,
}

impl TaskTransitionInput {
    pub fn new(command: TaskCommand) -> Self {
        Self {
            command,
            reason: None,
            blocked_reason: None,
        }
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    pub fn with_blocked_reason(mut self, reason: TaskBlockedReason) -> Self {
        self.blocked_reason = Some(reason);
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateWorkerInput {
    pub task_id: TaskId,
    pub agent_id: String,
    pub isolation_mode: IsolationMode,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub parent_worker_id: Option<WorkerId>,
}

impl CreateWorkerInput {
    pub fn new(task_id: TaskId, agent_id: impl Into<String>) -> Self {
        Self {
            task_id,
            agent_id: agent_id.into(),
            isolation_mode: IsolationMode::Worktree,
            lease_expires_at: None,
            parent_worker_id: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateTurnInput {
    pub id: Option<TurnId>,
    pub input_artifact_id: Option<String>,
    pub thread_id: Option<ThreadId>,
    pub task_id: Option<TaskId>,
    pub worker_id: Option<WorkerId>,
    pub provider_session_id: Option<ProviderSessionId>,
    pub actor_kind: String,
    pub actor_id: String,
    pub sequence: Option<u64>,
}

impl CreateTurnInput {
    pub fn for_task(task_id: TaskId, worker_id: Option<WorkerId>) -> Self {
        Self {
            id: None,
            input_artifact_id: None,
            thread_id: None,
            task_id: Some(task_id),
            worker_id,
            provider_session_id: None,
            actor_kind: "agent".to_string(),
            actor_id: "agent".to_string(),
            sequence: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CancellationKey {
    target: CancellationTarget,
    target_id: String,
    generation: u64,
}

pub struct SqliteStore {
    writer: Mutex<Connection>,
    path: Option<PathBuf>,
    cancellation_handles: Mutex<HashMap<CancellationKey, CancellationHandle>>,
}

impl SqliteStore {
    pub fn open(path: impl AsRef<Path>) -> StoreResult<Self> {
        Self::open_with_options(path, StoreOptions::default())
    }

    pub fn open_with_options(path: impl AsRef<Path>, options: StoreOptions) -> StoreResult<Self> {
        let path = path.as_ref().to_path_buf();
        let mut connection = Connection::open(&path)?;
        configure_connection(&mut connection, options, true)?;
        migrate(&mut connection)?;
        Ok(Self {
            writer: Mutex::new(connection),
            path: Some(path),
            cancellation_handles: Mutex::new(HashMap::new()),
        })
    }

    pub fn in_memory() -> StoreResult<Self> {
        Self::in_memory_with_options(StoreOptions::default())
    }

    pub fn in_memory_with_options(options: StoreOptions) -> StoreResult<Self> {
        let mut connection = Connection::open_in_memory()?;
        configure_connection(&mut connection, options, true)?;
        migrate(&mut connection)?;
        Ok(Self {
            writer: Mutex::new(connection),
            path: None,
            cancellation_handles: Mutex::new(HashMap::new()),
        })
    }

    pub fn open_reader(path: impl AsRef<Path>) -> StoreResult<Connection> {
        let mut connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?;
        configure_connection(&mut connection, StoreOptions::default(), false)?;
        Ok(connection)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn journal_mode(&self) -> StoreResult<String> {
        self.read(|connection| {
            Ok(connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?)
        })
    }

    pub fn foreign_keys_enabled(&self) -> StoreResult<bool> {
        self.read(|connection| {
            Ok(connection.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))? == 1)
        })
    }

    fn write<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> StoreResult<T>,
    ) -> StoreResult<T> {
        let mut connection = self.writer.lock().map_err(|_| StoreError::PoisonedLock)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = operation(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    fn read<T>(&self, operation: impl FnOnce(&Connection) -> StoreResult<T>) -> StoreResult<T> {
        let connection = self.writer.lock().map_err(|_| StoreError::PoisonedLock)?;
        operation(&connection)
    }

    pub fn create_project(
        &self,
        input: CreateProjectInput,
        actor: &Actor,
    ) -> StoreResult<ProjectRecord> {
        self.write(|transaction| {
            let now = Utc::now();
            let record = ProjectRecord {
                id: ProjectId::new(),
                name: input.name.clone(),
                root_path: input.root_path.clone(),
                default_branch: input.default_branch.clone(),
                settings: input.settings.clone(),
                created_at: now,
                archived_at: None,
            };
            insert_project(transaction, &record)?;
            let payload = object_payload([
                ("projectId".to_string(), json!(record.id.to_string())),
                ("name".to_string(), json!(record.name)),
                ("rootPath".to_string(), json!(record.root_path)),
            ]);
            append_fact(
                transaction,
                envelope(
                    "project.created",
                    "project",
                    record.id.as_str(),
                    Some(record.id.to_string()),
                    None,
                    None,
                    None,
                    actor,
                    payload,
                ),
                audit_fact(
                    actor,
                    "project.create",
                    "project",
                    record.id.as_str(),
                    "project registered locally",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn open_project_by_path(&self, root_path: &str) -> StoreResult<Option<ProjectRecord>> {
        self.read(|connection| {
            query_one_json(
                connection,
                "SELECT record_json FROM projects WHERE root_path = ?1",
                params![root_path],
            )
        })
    }

    pub fn get_project(&self, project_id: &ProjectId) -> StoreResult<ProjectRecord> {
        self.read(|connection| load_project(connection, project_id))
    }

    /// Replace project settings JSON in one audited write. Settings remain schemaless
    /// at the store layer; composition owns key-level meaning and merge discipline.
    pub fn update_project_settings(
        &self,
        project_id: &ProjectId,
        settings: Value,
        actor: &Actor,
    ) -> StoreResult<ProjectRecord> {
        self.write(|transaction| {
            let mut project = load_project(transaction, project_id)?;
            project.settings = settings;
            transaction.execute(
                "UPDATE projects SET settings_json = ?2, record_json = ?3 WHERE id = ?1",
                params![
                    project.id.as_str(),
                    serde_json::to_string(&project.settings)?,
                    serde_json::to_string(&project)?,
                ],
            )?;
            append_fact(
                transaction,
                envelope(
                    "project.settings.changed",
                    "project",
                    project.id.as_str(),
                    Some(project.id.to_string()),
                    None,
                    None,
                    None,
                    actor,
                    object_payload([("projectId".to_string(), json!(project.id.to_string()))]),
                ),
                audit_fact(
                    actor,
                    "project.settings.update",
                    "project",
                    project.id.as_str(),
                    "project settings updated",
                ),
            )?;
            Ok(project)
        })
    }

    pub fn create_thread(
        &self,
        project_id: &ProjectId,
        title: impl Into<String>,
        actor: &Actor,
    ) -> StoreResult<ThreadRecord> {
        let title = title.into();
        self.write(|transaction| {
            load_project(transaction, project_id)?;
            let now = Utc::now();
            let record = ThreadRecord {
                id: ThreadId::new(),
                project_id: project_id.clone(),
                title: title.clone(),
                status: ThreadStatus::Active,
                created_by_actor: format!("{}:{}", actor_kind_name(actor), actor.id),
                created_at: now,
                updated_at: now,
            };
            insert_thread(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "thread.created",
                    "thread",
                    record.id.as_str(),
                    Some(project_id.to_string()),
                    None,
                    None,
                    None,
                    actor,
                    object_payload([
                        ("threadId".to_string(), json!(record.id.to_string())),
                        ("projectId".to_string(), json!(project_id.to_string())),
                        ("title".to_string(), json!(title)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "thread.create",
                    "thread",
                    record.id.as_str(),
                    "thread created",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn create_agent(
        &self,
        name: impl Into<String>,
        role: impl Into<String>,
        instructions_ref: impl Into<String>,
        actor: &Actor,
    ) -> StoreResult<AgentRecord> {
        let name = name.into();
        let role = role.into();
        let instructions_ref = instructions_ref.into();
        self.write(|transaction| {
            let record = AgentRecord {
                id: godmode_types::AgentId::new().to_string(),
                name: name.clone(),
                role: role.clone(),
                instructions_ref,
                capability_policy: json!({}),
                model_policy: json!({}),
                version: 1,
                enabled: true,
            };
            insert_agent(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "agent.registered",
                    "agent",
                    &record.id,
                    None,
                    None,
                    None,
                    None,
                    actor,
                    object_payload([
                        ("agentId".to_string(), json!(record.id.clone())),
                        ("name".to_string(), json!(name)),
                        ("role".to_string(), json!(role)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "agent.register",
                    "agent",
                    &record.id,
                    "agent registered",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn create_task(&self, input: CreateTaskInput, actor: &Actor) -> StoreResult<TaskRecord> {
        self.write(|transaction| {
            load_project(transaction, &input.project_id)?;
            if let Some(thread_id) = &input.thread_id {
                let thread = load_thread(transaction, thread_id)?;
                if thread.project_id != input.project_id {
                    return Err(StoreError::InvalidTransition {
                        entity: "task",
                        from: "foreign thread".to_string(),
                        command: "create".to_string(),
                    });
                }
            }
            let now = Utc::now();
            let record = TaskRecord {
                id: TaskId::new(),
                project_id: input.project_id.clone(),
                thread_id: input.thread_id.clone(),
                parent_task_id: None,
                title: input.title.clone(),
                instructions: input.instructions.clone(),
                status: TaskStatus::Draft,
                priority: input.priority,
                isolation_mode: input.isolation_mode,
                worktree_id: None,
                active_worker_id: None,
                attempt: 0,
                blocked_reason: None,
                review_policy: input.review_policy.clone(),
                budget_policy: input.budget_policy.clone(),
                created_at: now,
                updated_at: now,
                version: 0,
            };
            insert_task(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "task.created",
                    "task",
                    record.id.as_str(),
                    Some(record.project_id.to_string()),
                    Some(record.id.to_string()),
                    None,
                    None,
                    actor,
                    object_payload([
                        ("taskId".to_string(), json!(record.id.to_string())),
                        (
                            "projectId".to_string(),
                            json!(record.project_id.to_string()),
                        ),
                        ("title".to_string(), json!(record.title)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "task.create",
                    "task",
                    record.id.as_str(),
                    "task created",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn get_task(&self, task_id: &TaskId) -> StoreResult<TaskRecord> {
        self.read(|connection| load_task(connection, task_id))
    }

    pub fn list_tasks(&self, project_id: &ProjectId) -> StoreResult<Vec<TaskRecord>> {
        self.read(|connection| {
            query_json(
                connection,
                "SELECT record_json FROM tasks WHERE project_id = ?1 ORDER BY created_at, id",
                params![project_id.as_str()],
            )
        })
    }

    pub fn transition_task(
        &self,
        task_id: &TaskId,
        input: TaskTransitionInput,
        actor: &Actor,
    ) -> StoreResult<TaskRecord> {
        self.write(|transaction| {
            let mut task = load_task(transaction, task_id)?;
            let from = task.status;
            if input.command == TaskCommand::AcquireWorkerLease {
                return Err(invalid_transition(
                    "task",
                    from.to_string(),
                    "AcquireWorkerLease requires atomic admit_worker",
                ));
            }
            let to =
                input
                    .command
                    .target_status(from)
                    .ok_or(godmode_core::InvalidTaskTransition {
                        from,
                        command: input.command,
                    })?;
            if input.command == TaskCommand::EnvironmentReady {
                let active_worker_id = task.active_worker_id.clone().ok_or_else(|| {
                    invalid_transition(
                        "task",
                        from.to_string(),
                        "EnvironmentReady without worker lease",
                    )
                })?;
                let worker = load_worker(transaction, &active_worker_id)?;
                let lease_valid = worker
                    .lease_expires_at
                    .is_some_and(|expiry| expiry > Utc::now())
                    && !worker.status.is_terminal()
                    && worker.status != WorkerStatus::Lost;
                if !lease_valid {
                    return Err(invalid_transition(
                        "task",
                        from.to_string(),
                        "EnvironmentReady without a live non-expired worker lease",
                    ));
                }
            }
            let now = Utc::now();
            task.status = to;
            task.updated_at = now;
            task.version += 1;
            if input.command == TaskCommand::Retry {
                task.attempt += 1;
            }
            if to == TaskStatus::Blocked {
                task.blocked_reason = input.blocked_reason;
            } else {
                task.blocked_reason = None;
            }
            update_task(transaction, &task)?;
            append_fact(
                transaction,
                envelope(
                    "task.status.changed",
                    "task",
                    task.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(task.id.to_string()),
                    task.active_worker_id.as_ref().map(ToString::to_string),
                    None,
                    actor,
                    EventPayload::TaskStatusChanged(TaskStatusChangedPayload {
                        from,
                        to,
                        reason: input.reason.clone(),
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "task.transition",
                    "task",
                    task.id.as_str(),
                    input
                        .reason
                        .clone()
                        .unwrap_or_else(|| format!("task transition {from} -> {to}")),
                ),
            )?;
            Ok(task)
        })
    }

    pub fn create_worker(
        &self,
        input: CreateWorkerInput,
        actor: &Actor,
    ) -> StoreResult<WorkerRecord> {
        self.write(|transaction| {
            let task = load_task(transaction, &input.task_id)?;
            load_agent(transaction, &input.agent_id)?;
            let generation = next_worker_generation(transaction, &input.task_id)?;
            let record = WorkerRecord {
                id: WorkerId::new(),
                task_id: input.task_id.clone(),
                agent_id: input.agent_id.clone(),
                parent_worker_id: input.parent_worker_id.clone(),
                runtime_session_id: None,
                generation,
                status: WorkerStatus::Created,
                isolation_mode: input.isolation_mode,
                lease_expires_at: input.lease_expires_at,
                heartbeat_at: None,
                last_meaningful_progress_at: None,
                started_at: None,
                finished_at: None,
                exit_summary: None,
            };
            insert_worker(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "worker.created",
                    "worker",
                    record.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(task.id.to_string()),
                    Some(record.id.to_string()),
                    None,
                    actor,
                    object_payload([
                        ("workerId".to_string(), json!(record.id.to_string())),
                        ("taskId".to_string(), json!(task.id.to_string())),
                        ("agentId".to_string(), json!(record.agent_id)),
                        ("generation".to_string(), json!(generation)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "worker.create",
                    "worker",
                    record.id.as_str(),
                    "worker record created",
                ),
            )?;
            Ok(record)
        })
    }

    /// Atomic single-task admission: create the worker lease and move a queued task
    /// to provisioning in the same transaction with both domain and audit facts.
    pub fn admit_worker(
        &self,
        task_id: &TaskId,
        agent_id: &str,
        isolation_mode: IsolationMode,
        lease_expires_at: DateTime<Utc>,
        actor: &Actor,
    ) -> StoreResult<(TaskRecord, WorkerRecord)> {
        self.write(|transaction| {
            let mut task = load_task(transaction, task_id)?;
            load_agent(transaction, agent_id)?;
            if has_active_worker(transaction, task_id)? {
                return Err(StoreError::InvalidTransition {
                    entity: "worker",
                    from: "active worker exists".to_string(),
                    command: "admit".to_string(),
                });
            }
            let from = task.status;
            let to = TaskCommand::AcquireWorkerLease.target_status(from).ok_or(
                godmode_core::InvalidTaskTransition {
                    from,
                    command: TaskCommand::AcquireWorkerLease,
                },
            )?;
            let now = Utc::now();
            let generation = next_worker_generation(transaction, task_id)?;
            let worker = WorkerRecord {
                id: WorkerId::new(),
                task_id: task_id.clone(),
                agent_id: agent_id.to_string(),
                parent_worker_id: None,
                runtime_session_id: None,
                generation,
                status: WorkerStatus::Created,
                isolation_mode,
                lease_expires_at: Some(lease_expires_at),
                heartbeat_at: Some(now),
                last_meaningful_progress_at: Some(now),
                started_at: None,
                finished_at: None,
                exit_summary: None,
            };
            insert_worker(transaction, &worker)?;
            task.status = to;
            task.active_worker_id = Some(worker.id.clone());
            task.attempt += 1;
            task.updated_at = now;
            task.version += 1;
            update_task(transaction, &task)?;
            append_fact(
                transaction,
                envelope(
                    "worker.created",
                    "worker",
                    worker.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(task.id.to_string()),
                    Some(worker.id.to_string()),
                    None,
                    actor,
                    object_payload([
                        ("workerId".to_string(), json!(worker.id.to_string())),
                        ("taskId".to_string(), json!(task.id.to_string())),
                        ("agentId".to_string(), json!(agent_id)),
                        ("generation".to_string(), json!(generation)),
                        ("leaseExpiresAt".to_string(), json!(lease_expires_at)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "worker.create",
                    "worker",
                    worker.id.as_str(),
                    "worker lease created by admission",
                ),
            )?;
            append_fact(
                transaction,
                envelope(
                    "task.status.changed",
                    "task",
                    task.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(task.id.to_string()),
                    Some(worker.id.to_string()),
                    None,
                    actor,
                    EventPayload::TaskStatusChanged(TaskStatusChangedPayload {
                        from,
                        to,
                        reason: Some("worker lease acquired".to_string()),
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "task.transition",
                    "task",
                    task.id.as_str(),
                    "worker lease acquired",
                ),
            )?;
            Ok((task, worker))
        })
    }

    pub fn get_worker(&self, worker_id: &WorkerId) -> StoreResult<WorkerRecord> {
        self.read(|connection| load_worker(connection, worker_id))
    }

    pub fn transition_worker(
        &self,
        worker_id: &WorkerId,
        command: WorkerCommand,
        reason: Option<String>,
        actor: &Actor,
    ) -> StoreResult<WorkerRecord> {
        self.write(|transaction| {
            let mut worker = load_worker(transaction, worker_id)?;
            let task = load_task(transaction, &worker.task_id)?;
            let from = worker.status;
            let to = worker_transition(from, command).ok_or_else(|| {
                invalid_transition(
                    "worker",
                    enum_string(&from, "worker status").unwrap_or_else(|_| "unknown".to_string()),
                    format!("{command:?}"),
                )
            })?;
            let now = Utc::now();
            worker.status = to;
            if matches!(to, WorkerStatus::Starting | WorkerStatus::Running)
                && worker.started_at.is_none()
            {
                worker.started_at = Some(now);
            }
            if to.is_terminal() {
                worker.finished_at = Some(now);
            }
            if command == WorkerCommand::MarkLost {
                worker.exit_summary = Some(
                    reason
                        .clone()
                        .unwrap_or_else(|| "worker ownership could not be proven".to_string()),
                );
            }
            update_worker(transaction, &worker)?;
            if to.is_terminal() {
                clear_active_worker_if_current(transaction, &worker.task_id, &worker.id)?;
            }
            append_fact(
                transaction,
                envelope(
                    "worker.status.changed",
                    "worker",
                    worker.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(worker.task_id.to_string()),
                    Some(worker.id.to_string()),
                    None,
                    actor,
                    EventPayload::WorkerStatusChanged(WorkerStatusChangedPayload {
                        worker_id: worker.id.to_string(),
                        from,
                        to,
                        reason: reason.clone(),
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "worker.transition",
                    "worker",
                    worker.id.as_str(),
                    reason.unwrap_or_else(|| format!("worker transition {from:?} -> {to:?}")),
                ),
            )?;
            Ok(worker)
        })
    }

    pub fn heartbeat_worker(
        &self,
        worker_id: &WorkerId,
        heartbeat_at: DateTime<Utc>,
        lease_expires_at: DateTime<Utc>,
        actor: &Actor,
    ) -> StoreResult<WorkerRecord> {
        self.write(|transaction| {
            let mut worker = load_worker(transaction, worker_id)?;
            let task = load_task(transaction, &worker.task_id)?;
            if worker.status.is_terminal() || worker.status == WorkerStatus::Lost {
                return Err(invalid_transition(
                    "worker",
                    format!("{:?}", worker.status),
                    "heartbeat",
                ));
            }
            worker.heartbeat_at = Some(heartbeat_at);
            worker.last_meaningful_progress_at = Some(heartbeat_at);
            worker.lease_expires_at = Some(lease_expires_at);
            update_worker(transaction, &worker)?;
            append_fact(
                transaction,
                envelope(
                    "worker.heartbeat",
                    "worker",
                    worker.id.as_str(),
                    Some(task.project_id.to_string()),
                    Some(worker.task_id.to_string()),
                    Some(worker.id.to_string()),
                    None,
                    actor,
                    object_payload([
                        ("workerId".to_string(), json!(worker.id.to_string())),
                        ("heartbeatAt".to_string(), json!(heartbeat_at)),
                        ("leaseExpiresAt".to_string(), json!(lease_expires_at)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "worker.heartbeat",
                    "worker",
                    worker.id.as_str(),
                    "worker heartbeat recorded",
                ),
            )?;
            Ok(worker)
        })
    }

    pub fn bind_worktree(
        &self,
        task_id: &TaskId,
        path: impl Into<String>,
        branch: impl Into<String>,
        base_revision: impl Into<String>,
        actor: &Actor,
    ) -> StoreResult<WorktreeRecord> {
        let path = path.into();
        let branch = branch.into();
        let base_revision = base_revision.into();
        self.write(|transaction| {
            let mut task = load_task(transaction, task_id)?;
            let now = Utc::now();
            let worktree = WorktreeRecord {
                id: godmode_types::new_uuid_v7_string(),
                project_id: task.project_id.clone(),
                path: path.clone(),
                branch: branch.clone(),
                base_revision: base_revision.clone(),
                owner_task_id: Some(task_id.clone()),
                status: godmode_types::WorktreeStatus::Active,
                created_at: now,
                removed_at: None,
            };
            insert_worktree(transaction, &worktree)?;
            task.worktree_id = Some(worktree.id.clone());
            task.updated_at = now;
            task.version += 1;
            update_task(transaction, &task)?;
            append_fact(
                transaction,
                envelope(
                    "worktree.bound",
                    "worktree",
                    &worktree.id,
                    Some(task.project_id.to_string()),
                    Some(task.id.to_string()),
                    task.active_worker_id.as_ref().map(ToString::to_string),
                    None,
                    actor,
                    object_payload([
                        ("worktreeId".to_string(), json!(worktree.id.clone())),
                        ("taskId".to_string(), json!(task.id.to_string())),
                        ("path".to_string(), json!(path)),
                        ("branch".to_string(), json!(branch)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "worktree.bind",
                    "worktree",
                    &worktree.id,
                    "task bound to dedicated worktree",
                ),
            )?;
            Ok(worktree)
        })
    }

    pub fn create_turn(&self, input: CreateTurnInput, actor: &Actor) -> StoreResult<TurnRecord> {
        self.write(|transaction| {
            if let Some(task_id) = &input.task_id {
                load_task(transaction, task_id)?;
            }
            if let Some(thread_id) = &input.thread_id {
                load_thread(transaction, thread_id)?;
            }
            if let Some(worker_id) = &input.worker_id {
                load_worker(transaction, worker_id)?;
            }
            if let Some(provider_session_id) = &input.provider_session_id {
                load_provider_session(transaction, provider_session_id)?;
            }
            let sequence = match input.sequence {
                Some(sequence) => sequence,
                None => next_turn_sequence(transaction, input.thread_id.as_ref())?,
            };
            let record = TurnRecord {
                id: input.id.clone().unwrap_or_default(),
                thread_id: input.thread_id.clone(),
                task_id: input.task_id.clone(),
                worker_id: input.worker_id.clone(),
                provider_session_id: input.provider_session_id.clone(),
                actor_kind: input.actor_kind.clone(),
                actor_id: input.actor_id.clone(),
                status: TurnStatus::Created,
                sequence,
                input_artifact_id: input.input_artifact_id.clone(),
                output_artifact_id: None,
                cancellation_reason: None,
                created_at: Utc::now(),
                started_at: None,
                finished_at: None,
            };
            insert_turn(transaction, &record)?;
            let project_id = input
                .task_id
                .as_ref()
                .map(|task_id| {
                    load_task(transaction, task_id).map(|task| task.project_id.to_string())
                })
                .transpose()?;
            append_fact(
                transaction,
                envelope(
                    "turn.created",
                    "turn",
                    record.id.as_str(),
                    project_id,
                    input.task_id.as_ref().map(ToString::to_string),
                    input.worker_id.as_ref().map(ToString::to_string),
                    Some(record.id.to_string()),
                    actor,
                    object_payload([
                        ("turnId".to_string(), json!(record.id.to_string())),
                        ("sequence".to_string(), json!(sequence)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "turn.create",
                    "turn",
                    record.id.as_str(),
                    "turn recorded",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn get_turn(&self, turn_id: &TurnId) -> StoreResult<TurnRecord> {
        self.read(|connection| load_turn(connection, turn_id))
    }

    /// Link an already-persisted input artifact to an existing turn. Evidence cannot
    /// reference a turn before the turn row exists, so composition performs this as
    /// a deliberate two-step fact rather than relying on a circular foreign key.
    pub fn link_turn_input_artifact(
        &self,
        turn_id: &TurnId,
        artifact_id: &str,
        actor: &Actor,
    ) -> StoreResult<TurnRecord> {
        self.write(|transaction| {
            let mut turn = load_turn(transaction, turn_id)?;
            let artifact_exists: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM artifacts WHERE id = ?1)",
                params![artifact_id],
                |row| row.get(0),
            )?;
            if !artifact_exists {
                return Err(StoreError::NotFound {
                    entity: "artifact",
                    id: artifact_id.to_string(),
                });
            }
            turn.input_artifact_id = Some(artifact_id.to_string());
            update_turn(transaction, &turn)?;
            let project_id = turn
                .task_id
                .as_ref()
                .map(|task_id| {
                    load_task(transaction, task_id).map(|task| task.project_id.to_string())
                })
                .transpose()?;
            append_fact(
                transaction,
                envelope(
                    "turn.input.linked",
                    "turn",
                    turn.id.as_str(),
                    project_id,
                    turn.task_id.as_ref().map(ToString::to_string),
                    turn.worker_id.as_ref().map(ToString::to_string),
                    Some(turn.id.to_string()),
                    actor,
                    object_payload([
                        ("turnId".to_string(), json!(turn.id.to_string())),
                        ("artifactId".to_string(), json!(artifact_id)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "turn.input.link",
                    "turn",
                    turn.id.as_str(),
                    "turn input artifact linked",
                ),
            )?;
            Ok(turn)
        })
    }

    pub fn transition_turn(
        &self,
        turn_id: &TurnId,
        command: TurnCommand,
        reason: Option<String>,
        actor: &Actor,
    ) -> StoreResult<TurnRecord> {
        self.write(|transaction| {
            let mut turn = load_turn(transaction, turn_id)?;
            let project_id = turn
                .task_id
                .as_ref()
                .map(|task_id| {
                    load_task(transaction, task_id).map(|task| task.project_id.to_string())
                })
                .transpose()?;
            let from = turn.status;
            let to = turn_transition(from, command).ok_or_else(|| {
                invalid_transition("turn", format!("{from:?}"), format!("{command:?}"))
            })?;
            let now = Utc::now();
            turn.status = to;
            if matches!(to, TurnStatus::Streaming) && turn.started_at.is_none() {
                turn.started_at = Some(now);
            }
            if to.is_terminal() {
                turn.finished_at = Some(now);
            }
            if to == TurnStatus::Cancelled || to == TurnStatus::Cancelling {
                turn.cancellation_reason = reason.clone();
            }
            update_turn(transaction, &turn)?;
            let mut additional = BTreeMap::new();
            if let Some(reason) = &reason {
                additional.insert("reason".to_string(), json!(reason));
            }
            let (event_type, payload) = turn_lifecycle_event(turn.id.as_str(), to, additional);
            append_fact(
                transaction,
                envelope(
                    event_type,
                    "turn",
                    turn.id.as_str(),
                    project_id,
                    turn.task_id.as_ref().map(ToString::to_string),
                    turn.worker_id.as_ref().map(ToString::to_string),
                    Some(turn.id.to_string()),
                    actor,
                    payload,
                ),
                audit_fact(
                    actor,
                    "turn.transition",
                    "turn",
                    turn.id.as_str(),
                    reason.unwrap_or_else(|| format!("turn transition {from:?} -> {to:?}")),
                ),
            )?;
            Ok(turn)
        })
    }

    pub fn create_provider_account(
        &self,
        provider: impl Into<String>,
        label: impl Into<String>,
        base_url: impl Into<String>,
        secret_ref: Option<String>,
        metadata: Value,
        actor: &Actor,
    ) -> StoreResult<ProviderAccountRecord> {
        let provider = provider.into();
        let label = label.into();
        let base_url = base_url.into();
        if let Some(secret_ref) = &secret_ref {
            if !secret_ref.starts_with(SECRET_REFERENCE_PREFIX) {
                return Err(StoreError::InvalidSecretReference(secret_ref.clone()));
            }
        }
        self.write(|transaction| {
            let record = ProviderAccountRecord {
                id: ProviderAccountId::new(),
                provider: provider.clone(),
                label: label.clone(),
                base_url: base_url.clone(),
                secret_ref,
                enabled: true,
                metadata,
                created_at: Utc::now(),
            };
            insert_provider_account(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "provider.account.registered",
                    "provider-account",
                    record.id.as_str(),
                    None,
                    None,
                    None,
                    None,
                    actor,
                    object_payload([
                        (
                            "providerAccountId".to_string(),
                            json!(record.id.to_string()),
                        ),
                        ("provider".to_string(), json!(provider)),
                        ("label".to_string(), json!(label)),
                        ("baseUrl".to_string(), json!(base_url)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "provider.account.register",
                    "provider-account",
                    record.id.as_str(),
                    "non-secret provider account reference registered",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn register_provider_model(
        &self,
        account_id: &ProviderAccountId,
        provider_model_id: impl Into<String>,
        display_name: impl Into<String>,
        capabilities: Value,
        pricing_version: Option<String>,
        actor: &Actor,
    ) -> StoreResult<ProviderModelRecord> {
        let provider_model_id = provider_model_id.into();
        let display_name = display_name.into();
        self.write(|transaction| {
            load_provider_account(transaction, account_id)?;
            let record = ProviderModelRecord {
                id: godmode_types::new_uuid_v7_string(),
                account_id: account_id.clone(),
                provider_model_id: provider_model_id.clone(),
                display_name: display_name.clone(),
                capabilities,
                pricing_version,
                enabled: true,
            };
            insert_provider_model(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "provider.model.registered",
                    "provider-model",
                    &record.id,
                    None,
                    None,
                    None,
                    None,
                    actor,
                    object_payload([
                        ("providerModelRowId".to_string(), json!(record.id.clone())),
                        (
                            "providerAccountId".to_string(),
                            json!(account_id.to_string()),
                        ),
                        ("providerModelId".to_string(), json!(provider_model_id)),
                        ("displayName".to_string(), json!(display_name)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "provider.model.register",
                    "provider-model",
                    &record.id,
                    "provider model metadata registered",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn open_provider_session(
        &self,
        account_id: &ProviderAccountId,
        provider_model_row_id: &str,
        runtime_kind: impl Into<String>,
        external_session_id: Option<String>,
        actor: &Actor,
    ) -> StoreResult<ProviderSessionRecord> {
        let runtime_kind = runtime_kind.into();
        self.write(|transaction| {
            load_provider_account(transaction, account_id)?;
            load_provider_model(transaction, provider_model_row_id)?;
            let record = ProviderSessionRecord {
                id: ProviderSessionId::new(),
                account_id: account_id.clone(),
                provider_model_id: provider_model_row_id.to_string(),
                runtime_kind: runtime_kind.clone(),
                external_session_id,
                status: ProviderSessionStatus::Connecting,
                opened_at: Utc::now(),
                last_used_at: None,
                closed_at: None,
            };
            insert_provider_session(transaction, &record)?;
            append_fact(
                transaction,
                envelope(
                    "provider.session.opened",
                    "provider-session",
                    record.id.as_str(),
                    None,
                    None,
                    None,
                    None,
                    actor,
                    object_payload([
                        (
                            "providerSessionId".to_string(),
                            json!(record.id.to_string()),
                        ),
                        (
                            "providerAccountId".to_string(),
                            json!(account_id.to_string()),
                        ),
                        ("runtimeKind".to_string(), json!(runtime_kind)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "provider.session.open",
                    "provider-session",
                    record.id.as_str(),
                    "provider session reference opened without secret material",
                ),
            )?;
            Ok(record)
        })
    }

    pub fn record_usage(
        &self,
        record: UsageCostRecord,
        actor: &Actor,
    ) -> StoreResult<UsageRecordOutcome> {
        record.validate_cost_semantics()?;
        self.write(|transaction| {
            if let Some(existing_json) = query_optional_string(
                transaction,
                "SELECT record_json FROM usage_records WHERE idempotency_key = ?1",
                params![record.idempotency_key],
            )? {
                let existing: UsageCostRecord = serde_json::from_str(&existing_json)?;
                if serde_json::to_value(&existing)? == serde_json::to_value(&record)? {
                    return Ok(UsageRecordOutcome {
                        id: existing.id,
                        inserted: false,
                    });
                }
                return Err(StoreError::IdempotencyConflict {
                    key: record.idempotency_key.clone(),
                });
            }
            insert_usage_record(transaction, &record)?;
            let project_id = record
                .task_id
                .as_ref()
                .map(|task_id| {
                    load_task(transaction, &TaskId::from_string(task_id.clone()))
                        .map(|task| task.project_id.to_string())
                })
                .transpose()?;
            append_fact(
                transaction,
                envelope(
                    "usage.recorded",
                    "usage-record",
                    &record.id,
                    project_id,
                    record.task_id.clone(),
                    record.worker_id.clone(),
                    record.turn_id.clone(),
                    actor,
                    EventPayload::UsageRecorded(UsageRecordedPayload {
                        usage_record_id: record.id.clone(),
                        cost_micro_usd: record.cost_micro_usd,
                        cost_status: Some(record.cost_status),
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "usage.record",
                    "usage-record",
                    &record.id,
                    "usage/cost record recorded",
                ),
            )?;
            Ok(UsageRecordOutcome {
                id: record.id.clone(),
                inserted: true,
            })
        })
    }

    /// List canonical usage/cost records for a project, optionally narrowed to one task.
    /// Taskless records are not included in project reads because project attribution is
    /// intentionally derived from task ownership rather than duplicated provider metadata.
    pub fn list_usage_records(
        &self,
        project_id: &ProjectId,
        task_id: Option<&str>,
    ) -> StoreResult<Vec<UsageCostRecord>> {
        self.read(|connection| {
            if let Some(task_id) = task_id {
                query_json(
                    connection,
                    "SELECT record_json FROM usage_records WHERE task_id = ?1 ORDER BY created_at, id",
                    params![task_id],
                )
            } else {
                query_json(
                    connection,
                    "SELECT u.record_json FROM usage_records u
                     JOIN tasks t ON t.id = u.task_id
                     WHERE t.project_id = ?1
                     ORDER BY u.created_at, u.id",
                    params![project_id.as_str()],
                )
            }
        })
    }

    /// List durable turn records for one task in creation order.
    pub fn list_turns(&self, task_id: &TaskId) -> StoreResult<Vec<TurnRecord>> {
        self.read(|connection| {
            query_json(
                connection,
                "SELECT record_json FROM turns WHERE task_id = ?1 ORDER BY created_at, sequence, id",
                params![task_id.as_str()],
            )
        })
    }

    /// Load one canonical evidence reference by evidence id.
    pub fn get_evidence(&self, evidence_id: &str) -> StoreResult<EvidenceReference> {
        self.read(|connection| {
            query_one_json::<EvidenceReference, _>(
                connection,
                "SELECT reference_json FROM evidence_references WHERE id = ?1",
                params![evidence_id],
            )?
            .ok_or_else(|| StoreError::NotFound {
                entity: "evidence",
                id: evidence_id.to_string(),
            })
        })
    }

    /// List canonical evidence references for one task.
    pub fn list_evidence_for_task(&self, task_id: &TaskId) -> StoreResult<Vec<EvidenceReference>> {
        self.read(|connection| {
            query_json(
                connection,
                "SELECT reference_json FROM evidence_references WHERE task_id = ?1 ORDER BY created_at, id",
                params![task_id.as_str()],
            )
        })
    }

    pub fn attach_evidence(
        &self,
        project_id: &ProjectId,
        evidence: EvidenceReference,
        actor: &Actor,
    ) -> StoreResult<AttachedEvidence> {
        self.write(|transaction| {
            load_project(transaction, project_id)?;
            let artifact_id = evidence.id.clone();
            insert_artifact(transaction, project_id, &artifact_id, &evidence)?;
            insert_evidence_reference(transaction, project_id, &artifact_id, &evidence)?;
            append_fact(
                transaction,
                envelope(
                    "artifact.recorded",
                    "artifact",
                    &evidence.id,
                    Some(project_id.to_string()),
                    evidence.task_id.clone(),
                    evidence.worker_id.clone(),
                    evidence.turn_id.clone(),
                    actor,
                    EventPayload::ArtifactRecorded(ArtifactRecordedPayload {
                        artifact_id: artifact_id.clone(),
                        evidence_ref: Some(evidence.id.clone()),
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "evidence.attach",
                    "evidence",
                    &evidence.id,
                    "evidence reference attached",
                ),
            )?;
            Ok(AttachedEvidence {
                artifact_id,
                evidence,
            })
        })
    }

    /// Append one externally produced domain event and its audit fact atomically.
    /// The store assigns the writer-global sequence during the transaction.
    pub fn append_domain_event(&self, event: EventEnvelope) -> StoreResult<EventEnvelope> {
        self.write(|transaction| {
            let audit = audit_fact(
                &event.actor,
                "domain.event.append",
                &event.aggregate_type,
                &event.aggregate_id,
                format!("{} recorded", event.event_type),
            );
            append_fact(transaction, event, audit).map(|(event, _)| event)
        })
    }

    /// Append a journal-only event without inventing a separate audit action; used
    /// for high-frequency normalized provider stream facts.
    pub fn append_stream_event(&self, event: EventEnvelope) -> StoreResult<EventEnvelope> {
        self.write(|transaction| append_event(transaction, event))
    }

    pub fn list_events(
        &self,
        project_id: Option<&ProjectId>,
        after_sequence: u64,
        limit: usize,
    ) -> StoreResult<Vec<EventEnvelope>> {
        self.read(|connection| {
            if let Some(project_id) = project_id {
                query_json(
                    connection,
                    "SELECT envelope_json FROM domain_events WHERE project_id = ?1 AND sequence > ?2 ORDER BY sequence LIMIT ?3",
                    params![project_id.as_str(), after_sequence as i64, limit as i64],
                )
            } else {
                query_json(
                    connection,
                    "SELECT envelope_json FROM domain_events WHERE sequence > ?1 ORDER BY sequence LIMIT ?2",
                    params![after_sequence as i64, limit as i64],
                )
            }
        })
    }

    pub fn list_audit_events(&self, limit: usize) -> StoreResult<Vec<AuditEvent>> {
        self.read(|connection| {
            query_json(
                connection,
                "SELECT audit_json FROM audit_events ORDER BY sequence LIMIT ?1",
                params![limit as i64],
            )
        })
    }

    pub fn event_count(&self) -> StoreResult<u64> {
        self.read(|connection| count_rows(connection, "domain_events"))
    }

    pub fn audit_count(&self) -> StoreResult<u64> {
        self.read(|connection| count_rows(connection, "audit_events"))
    }

    pub fn verify_audit_chain(&self) -> StoreResult<bool> {
        self.read(|connection| {
            let events: Vec<AuditEvent> = query_json(
                connection,
                "SELECT audit_json FROM audit_events ORDER BY sequence",
                params![],
            )?;
            let mut previous_hash = godmode_types::AUDIT_GENESIS_PREV_HASH.to_string();
            for (expected_sequence, event) in (1_u64..).zip(events) {
                let Some(chain) = event.hash_chain.as_ref() else {
                    return Ok(false);
                };
                if event.sequence != Some(expected_sequence) || chain.prev_hash != previous_hash {
                    return Ok(false);
                }
                let computed = compute_entry_hash(&event, expected_sequence, &chain.prev_hash)?;
                if computed != chain.entry_hash {
                    return Ok(false);
                }
                previous_hash = chain.entry_hash.clone();
            }
            Ok(true)
        })
    }

    pub fn task_snapshot(&self, task_id: &TaskId) -> StoreResult<TaskWorkerStateSnapshot> {
        self.read(|connection| build_task_snapshot(connection, task_id))
    }

    pub fn project_state_snapshot(
        &self,
        project_id: &ProjectId,
    ) -> StoreResult<ProjectStateSnapshot> {
        self.read(|connection| {
            let project = load_project(connection, project_id)?;
            let threads = query_json(
                connection,
                "SELECT record_json FROM threads WHERE project_id = ?1 ORDER BY created_at, id",
                params![project_id.as_str()],
            )?;
            let task_records: Vec<TaskRecord> = query_json(
                connection,
                "SELECT record_json FROM tasks WHERE project_id = ?1 ORDER BY created_at, id",
                params![project_id.as_str()],
            )?;
            let mut tasks = Vec::with_capacity(task_records.len());
            for task in task_records {
                tasks.push(build_task_snapshot(connection, &task.id)?);
            }
            let recovery_findings = query_json(
                connection,
                "SELECT record_json FROM recovery_findings WHERE project_id = ?1 ORDER BY created_at, id",
                params![project_id.as_str()],
            )?;
            Ok(ProjectStateSnapshot {
                project,
                threads,
                tasks,
                recovery_findings,
                latest_event_sequence: latest_sequence(connection, "domain_events")?,
                latest_audit_sequence: latest_sequence(connection, "audit_events")?,
            })
        })
    }

    /// Allocate a store-owned generation and register a new live cancellation handle.
    /// Re-registering the same logical target after restart receives the next durable
    /// generation, so stale handles cannot be confused with the live one.
    pub fn register_new_cancellation_handle(
        &self,
        target: CancellationTarget,
        target_id: impl Into<String>,
    ) -> StoreResult<CancellationHandle> {
        let target_id = target_id.into();
        let handle = self.write(|transaction| {
            let generation: i64 = transaction.query_row(
                "SELECT COALESCE(MAX(generation), 0) + 1 FROM cancellation_tokens
                 WHERE target = ?1 AND target_id = ?2",
                params![enum_string(&target, "cancellation target")?, target_id],
                |row| row.get(0),
            )?;
            let handle = CancellationHandle::new(target, target_id.clone(), generation as u64);
            let token = handle.token_ref();
            insert_cancellation_token(transaction, &token)?;
            append_fact(
                transaction,
                envelope(
                    "cancellation.token.registered",
                    "cancellation-token",
                    &token.id,
                    None,
                    (token.target == CancellationTarget::Task).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Worker).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Turn).then(|| token.target_id.clone()),
                    &Actor::system(),
                    object_payload([
                        ("tokenId".to_string(), json!(token.id)),
                        ("target".to_string(), json!(token.target)),
                        ("targetId".to_string(), json!(token.target_id)),
                        ("generation".to_string(), json!(token.generation)),
                    ]),
                ),
                audit_fact(
                    &Actor::system(),
                    "cancellation.token.register",
                    "cancellation-token",
                    &token.id,
                    "live cancellation token registered",
                ),
            )?;
            Ok(handle)
        })?;
        let token = handle.token_ref();
        self.cancellation_handles
            .lock()
            .map_err(|_| StoreError::PoisonedLock)?
            .insert(
                CancellationKey {
                    target,
                    target_id,
                    generation: token.generation,
                },
                handle.clone(),
            );
        Ok(handle)
    }

    pub fn register_cancellation_handle(&self, handle: CancellationHandle) -> StoreResult<()> {
        let token = handle.token_ref().clone();
        let key = CancellationKey {
            target: token.target,
            target_id: token.target_id.clone(),
            generation: token.generation,
        };
        self.write(|transaction| {
            insert_cancellation_token(transaction, &token)?;
            append_fact(
                transaction,
                envelope(
                    "cancellation.token.registered",
                    "cancellation-token",
                    &token.id,
                    None,
                    (token.target == CancellationTarget::Task).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Worker).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Turn).then(|| token.target_id.clone()),
                    &Actor::system(),
                    object_payload([
                        ("tokenId".to_string(), json!(token.id)),
                        ("target".to_string(), json!(token.target)),
                        ("targetId".to_string(), json!(token.target_id)),
                        ("generation".to_string(), json!(token.generation)),
                    ]),
                ),
                audit_fact(
                    &Actor::system(),
                    "cancellation.token.register",
                    "cancellation-token",
                    &token.id,
                    "live cancellation token registered",
                ),
            )?;
            Ok(())
        })?;
        self.cancellation_handles
            .lock()
            .map_err(|_| StoreError::PoisonedLock)?
            .insert(key, handle);
        Ok(())
    }

    pub fn live_cancellation_token(
        &self,
        target: CancellationTarget,
        target_id: &str,
        generation: Option<u64>,
    ) -> Option<CancellationToken> {
        let handles = self.cancellation_handles.lock().ok()?;
        if let Some(generation) = generation {
            return handles
                .get(&CancellationKey {
                    target,
                    target_id: target_id.to_string(),
                    generation,
                })
                .map(CancellationHandle::cancellation_token);
        }
        handles
            .iter()
            .filter(|(key, _)| key.target == target && key.target_id == target_id)
            .max_by_key(|(key, _)| key.generation)
            .map(|(_, handle)| handle.cancellation_token())
    }

    pub fn request_cancellation(
        &self,
        request: CancellationRequest,
        actor: &Actor,
    ) -> StoreResult<CancellationOutcome> {
        let requested_reason = request.reason;
        let (token, inserted_request_id) = self.write(|transaction| {
            let token = find_cancellation_token(transaction, &request)?.ok_or_else(|| {
                StoreError::NotFound {
                    entity: "cancellation-token",
                    id: format!("{:?}:{}", request.target, request.target_id),
                }
            })?;
            let next_state = match token.state {
                CancellationTokenState::Active => CancellationTokenState::CancelRequested,
                current => current,
            };
            if next_state != token.state {
                update_cancellation_token_state_row(
                    transaction,
                    &token.id,
                    next_state,
                    Some(requested_reason.unwrap_or(CancellationReason::Unknown)),
                )?;
            }
            insert_cancellation_request(transaction, &request, Some(&token.id))?;
            append_fact(
                transaction,
                envelope(
                    "cancellation.requested",
                    "cancellation-request",
                    &request.id,
                    (request.target == CancellationTarget::Project)
                        .then(|| request.target_id.clone()),
                    (request.target == CancellationTarget::Task).then(|| request.target_id.clone()),
                    (request.target == CancellationTarget::Worker)
                        .then(|| request.target_id.clone()),
                    (request.target == CancellationTarget::Turn).then(|| request.target_id.clone()),
                    actor,
                    EventPayload::CancellationRequested(CancellationRequestedPayload {
                        cancellation_id: request.id.clone(),
                        target: request.target,
                        target_id: request.target_id.clone(),
                        reason: request.reason,
                        additional: BTreeMap::new(),
                    }),
                ),
                audit_fact(
                    actor,
                    "cancellation.request",
                    "cancellation-request",
                    &request.id,
                    request
                        .reason
                        .as_ref()
                        .map(|reason| enum_string(reason, "cancellation reason"))
                        .transpose()?
                        .unwrap_or_else(|| "cancellation requested".to_string()),
                ),
            )?;
            Ok((token, request.id.clone()))
        })?;

        let key = CancellationKey {
            target: token.target,
            target_id: token.target_id.clone(),
            generation: token.generation,
        };
        let live_token_reached = self
            .cancellation_handles
            .lock()
            .map_err(|_| StoreError::PoisonedLock)?
            .get(&key)
            .map(|handle| {
                handle.cancel(requested_reason.unwrap_or(CancellationReason::Unknown));
                true
            })
            .unwrap_or(false);
        Ok(CancellationOutcome {
            request_id: inserted_request_id,
            token_id: token.id,
            generation: token.generation,
            live_token_reached,
        })
    }

    pub fn latest_cancellation_token(
        &self,
        target: CancellationTarget,
        target_id: &str,
    ) -> StoreResult<Option<CancellationTokenRef>> {
        self.read(|connection| {
            query_one_json::<CancellationTokenRef, _>(
                connection,
                "SELECT token_json FROM cancellation_tokens
                 WHERE target = ?1 AND target_id = ?2
                 ORDER BY generation DESC LIMIT 1",
                params![enum_string(&target, "cancellation target")?, target_id],
            )
        })
    }

    pub fn update_cancellation_token_state(
        &self,
        token_id: &str,
        state: CancellationTokenState,
        actor: &Actor,
    ) -> StoreResult<()> {
        self.write(|transaction| {
            let token = load_cancellation_token(transaction, token_id)?;
            update_cancellation_token_state_row(transaction, token_id, state, None)?;
            append_fact(
                transaction,
                envelope(
                    "cancellation.token.state.changed",
                    "cancellation-token",
                    token_id,
                    (token.target == CancellationTarget::Project).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Task).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Worker).then(|| token.target_id.clone()),
                    (token.target == CancellationTarget::Turn).then(|| token.target_id.clone()),
                    actor,
                    object_payload([
                        ("tokenId".to_string(), json!(token_id)),
                        ("state".to_string(), json!(state)),
                    ]),
                ),
                audit_fact(
                    actor,
                    "cancellation.token.transition",
                    "cancellation-token",
                    token_id,
                    "cancellation token state updated",
                ),
            )?;
            Ok(())
        })
    }

    pub fn reconcile_startup_now(&self) -> StoreResult<RecoveryReport> {
        self.reconcile_startup(Utc::now(), &Actor::system())
    }

    /// Conservative startup reconciliation. A store opened in a new process has no
    /// proof that old runtime ownership survives, so active workers become `lost`,
    /// in-flight turns become `failed`, partial worktree mutations are quarantined,
    /// and stale tokens expire. Nothing is silently completed.
    pub fn reconcile_startup(
        &self,
        now: DateTime<Utc>,
        actor: &Actor,
    ) -> StoreResult<RecoveryReport> {
        let live_token_ids: HashSet<String> = self
            .cancellation_handles
            .lock()
            .map_err(|_| StoreError::PoisonedLock)?
            .values()
            .map(|handle| handle.token_ref().id.clone())
            .collect();

        self.write(|transaction| {
            let mut report = RecoveryReport::default();
            let active_workers: Vec<WorkerRecord> = query_json(
                transaction,
                "SELECT record_json FROM workers WHERE status IN ('starting', 'running', 'waiting_input', 'completing')",
                params![],
            )?;
            for mut worker in active_workers {
                let task = load_task(transaction, &worker.task_id)?;
                let from = worker.status;
                let to = worker_transition(from, WorkerCommand::MarkLost).ok_or_else(|| {
                    invalid_transition("worker", format!("{from:?}"), "MarkLost")
                })?;
                worker.status = to;
                worker.exit_summary = Some(
                    "startup reconciliation could not prove runtime ownership".to_string(),
                );
                update_worker(transaction, &worker)?;
                append_fact(
                    transaction,
                    envelope(
                        "worker.status.changed",
                        "worker",
                        worker.id.as_str(),
                        Some(task.project_id.to_string()),
                        Some(task.id.to_string()),
                        Some(worker.id.to_string()),
                        None,
                        actor,
                        EventPayload::WorkerStatusChanged(WorkerStatusChangedPayload {
                            worker_id: worker.id.to_string(),
                            from,
                            to,
                            reason: Some("startup reconciliation: ownership unproven".to_string()),
                            additional: BTreeMap::new(),
                        }),
                    ),
                    audit_fact(
                        actor,
                        "recovery.worker.lost",
                        "worker",
                        worker.id.as_str(),
                        "active worker marked lost during startup reconciliation",
                    ),
                )?;
                report.workers_marked_lost += 1;

                if task.status == TaskStatus::Running {
                    let mut task = task.clone();
                    let task_from = task.status;
                    let task_to = TaskCommand::Block
                        .target_status(task_from)
                        .ok_or(godmode_core::InvalidTaskTransition {
                            from: task_from,
                            command: TaskCommand::Block,
                        })?;
                    task.status = task_to;
                    task.blocked_reason = Some(TaskBlockedReason::Recovery);
                    task.updated_at = now;
                    task.version += 1;
                    update_task(transaction, &task)?;
                    append_fact(
                        transaction,
                        envelope(
                            "task.status.changed",
                            "task",
                            task.id.as_str(),
                            Some(task.project_id.to_string()),
                            Some(task.id.to_string()),
                            Some(worker.id.to_string()),
                            None,
                            actor,
                            EventPayload::TaskStatusChanged(TaskStatusChangedPayload {
                                from: task_from,
                                to: task_to,
                                reason: Some("recovery decision required".to_string()),
                                additional: BTreeMap::new(),
                            }),
                        ),
                        audit_fact(
                            actor,
                            "recovery.task.block",
                            "task",
                            task.id.as_str(),
                            "task blocked because worker recovery requires a decision",
                        ),
                    )?;
                    report.tasks_marked_blocked += 1;
                }

                insert_recovery_finding(
                    transaction,
                    Some(task.project_id.clone()),
                    Some(worker.task_id.clone()),
                    Some(worker.id.clone()),
                    None,
                    "worker-lost",
                    RecoveryState::DecisionRequired,
                    "worker was active when the previous process ended; ownership is unproven",
                    false,
                    json!({"workerStatusBeforeRecovery": enum_string(&from, "worker status")?}),
                    now,
                    actor,
                )?;
                report.findings_recorded += 1;
            }

            let active_turns: Vec<TurnRecord> = query_json(
                transaction,
                "SELECT record_json FROM turns WHERE status IN ('queued', 'streaming', 'finalizing', 'cancelling')",
                params![],
            )?;
            for mut turn in active_turns {
                let from = turn.status;
                let to = turn_transition(from, TurnCommand::Fail).ok_or_else(|| {
                    invalid_transition("turn", format!("{from:?}"), "Fail")
                })?;
                turn.status = to;
                turn.finished_at = Some(now);
                update_turn(transaction, &turn)?;
                let project_id = turn
                    .task_id
                    .as_ref()
                    .map(|task_id| load_task(transaction, task_id).map(|task| task.project_id))
                    .transpose()?;
                let mut additional = BTreeMap::new();
                additional.insert(
                    "recovery".to_string(),
                    json!("startup-interrupted-no-live-stream"),
                );
                let (event_type, payload) = turn_lifecycle_event(turn.id.as_str(), to, additional);
                append_fact(
                    transaction,
                    envelope(
                        event_type,
                        "turn",
                        turn.id.as_str(),
                        project_id.as_ref().map(ToString::to_string),
                        turn.task_id.as_ref().map(ToString::to_string),
                        turn.worker_id.as_ref().map(ToString::to_string),
                        Some(turn.id.to_string()),
                        actor,
                        payload,
                    ),
                    audit_fact(
                        actor,
                        "recovery.turn.interrupted",
                        "turn",
                        turn.id.as_str(),
                        "in-flight turn marked failed because no live stream exists after startup",
                    ),
                )?;
                report.turns_marked_failed += 1;
                insert_recovery_finding(
                    transaction,
                    project_id,
                    turn.task_id.clone(),
                    turn.worker_id.clone(),
                    Some(turn.id.clone()),
                    "stream-interrupted",
                    RecoveryState::DecisionRequired,
                    "turn was in flight when the previous process ended; partial evidence is preserved",
                    true,
                    json!({"turnStatusBeforeRecovery": enum_string(&from, "turn status")?}),
                    now,
                    actor,
                )?;
                report.findings_recorded += 1;
            }

            let stale_tokens: Vec<CancellationTokenRef> = query_json(
                transaction,
                "SELECT token_json FROM cancellation_tokens WHERE state IN ('active', 'cancel-requested', 'cancelling')",
                params![],
            )?;
            for token in stale_tokens {
                if live_token_ids.contains(&token.id) {
                    continue;
                }
                update_cancellation_token_state_row(
                    transaction,
                    &token.id,
                    CancellationTokenState::Expired,
                    None,
                )?;
                append_fact(
                    transaction,
                    envelope(
                        "cancellation.token.expired",
                        "cancellation-token",
                        &token.id,
                        (token.target == CancellationTarget::Project).then(|| token.target_id.clone()),
                        (token.target == CancellationTarget::Task).then(|| token.target_id.clone()),
                        (token.target == CancellationTarget::Worker).then(|| token.target_id.clone()),
                        (token.target == CancellationTarget::Turn).then(|| token.target_id.clone()),
                        actor,
                        object_payload([
                            ("tokenId".to_string(), json!(token.id.clone())),
                            ("targetId".to_string(), json!(token.target_id.clone())),
                        ]),
                    ),
                    audit_fact(
                        actor,
                        "recovery.cancellation.expire",
                        "cancellation-token",
                        &token.id,
                        "stale cancellation token expired during startup reconciliation",
                    ),
                )?;
                report.cancellation_tokens_expired += 1;
            }

            let incomplete_worktrees: Vec<WorktreeRecord> = query_json(
                transaction,
                "SELECT record_json FROM worktrees WHERE status IN ('creating', 'removing')",
                params![],
            )?;
            for mut worktree in incomplete_worktrees {
                worktree.status = godmode_types::WorktreeStatus::Quarantined;
                update_worktree(transaction, &worktree)?;
                append_fact(
                    transaction,
                    envelope(
                        "worktree.quarantined",
                        "worktree",
                        &worktree.id,
                        Some(worktree.project_id.to_string()),
                        worktree.owner_task_id.as_ref().map(ToString::to_string),
                        None,
                        None,
                        actor,
                        object_payload([
                            ("worktreeId".to_string(), json!(worktree.id.clone())),
                            ("path".to_string(), json!(worktree.path.clone())),
                        ]),
                    ),
                    audit_fact(
                        actor,
                        "recovery.worktree.quarantine",
                        "worktree",
                        &worktree.id,
                        "incomplete worktree mutation quarantined during startup reconciliation",
                    ),
                )?;
                insert_recovery_finding(
                    transaction,
                    Some(worktree.project_id.clone()),
                    worktree.owner_task_id.clone(),
                    None,
                    None,
                    "worktree-quarantined",
                    RecoveryState::Quarantined,
                    "worktree creation or removal was incomplete at startup",
                    false,
                    json!({"path": worktree.path}),
                    now,
                    actor,
                )?;
                report.worktrees_quarantined += 1;
                report.findings_recorded += 1;
            }

            Ok(report)
        })
    }
}

fn configure_connection(
    connection: &mut Connection,
    options: StoreOptions,
    writer: bool,
) -> StoreResult<()> {
    connection.busy_timeout(options.busy_timeout)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    if writer {
        connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
    }
    Ok(())
}

fn invalid_transition(
    entity: &'static str,
    from: String,
    command: impl Into<String>,
) -> StoreError {
    StoreError::InvalidTransition {
        entity,
        from,
        command: command.into(),
    }
}

fn actor_kind_name(actor: &Actor) -> &'static str {
    match actor.kind {
        godmode_types::ActorKind::User => "user",
        godmode_types::ActorKind::Agent => "agent",
        godmode_types::ActorKind::Worker => "worker",
        godmode_types::ActorKind::Plugin => "plugin",
        godmode_types::ActorKind::Mcp => "mcp",
        godmode_types::ActorKind::System => "system",
        godmode_types::ActorKind::Coordinator => "coordinator",
    }
}

fn query_json<T, P>(connection: &Connection, sql: &str, params: P) -> StoreResult<Vec<T>>
where
    T: DeserializeOwned,
    P: Params,
{
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(params, |row| row.get::<_, String>(0))?;
    let mut output = Vec::new();
    for row in rows {
        output.push(serde_json::from_str(&row?)?);
    }
    Ok(output)
}

fn query_one_json<T, P>(connection: &Connection, sql: &str, params: P) -> StoreResult<Option<T>>
where
    T: DeserializeOwned,
    P: Params,
{
    let Some(json) = query_optional_string(connection, sql, params)? else {
        return Ok(None);
    };
    Ok(Some(serde_json::from_str(&json)?))
}

fn query_optional_string<P>(
    connection: &Connection,
    sql: &str,
    params: P,
) -> StoreResult<Option<String>>
where
    P: Params,
{
    Ok(connection
        .query_row(sql, params, |row| row.get::<_, String>(0))
        .optional()?)
}

fn count_rows(connection: &Connection, table: &'static str) -> StoreResult<u64> {
    let sql = match table {
        "domain_events" => "SELECT COUNT(*) FROM domain_events",
        "audit_events" => "SELECT COUNT(*) FROM audit_events",
        _ => unreachable!("count table allowlist"),
    };
    Ok(connection.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
}

fn latest_sequence(connection: &Connection, table: &'static str) -> StoreResult<u64> {
    let sql = match table {
        "domain_events" => "SELECT COALESCE(MAX(sequence), 0) FROM domain_events",
        "audit_events" => "SELECT COALESCE(MAX(sequence), 0) FROM audit_events",
        _ => unreachable!("sequence table allowlist"),
    };
    Ok(connection.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
}

fn load_project(connection: &Connection, id: &ProjectId) -> StoreResult<ProjectRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM projects WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "project",
        id: id.to_string(),
    })
}

fn load_thread(connection: &Connection, id: &ThreadId) -> StoreResult<ThreadRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM threads WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "thread",
        id: id.to_string(),
    })
}

fn load_agent(connection: &Connection, id: &str) -> StoreResult<AgentRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM agents WHERE id = ?1",
        params![id],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "agent",
        id: id.to_string(),
    })
}

fn load_task(connection: &Connection, id: &TaskId) -> StoreResult<TaskRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM tasks WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "task",
        id: id.to_string(),
    })
}

fn load_worker(connection: &Connection, id: &WorkerId) -> StoreResult<WorkerRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM workers WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "worker",
        id: id.to_string(),
    })
}

fn load_turn(connection: &Connection, id: &TurnId) -> StoreResult<TurnRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM turns WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "turn",
        id: id.to_string(),
    })
}

fn load_worktree(connection: &Connection, id: &str) -> StoreResult<WorktreeRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM worktrees WHERE id = ?1",
        params![id],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "worktree",
        id: id.to_string(),
    })
}

fn load_provider_account(
    connection: &Connection,
    id: &ProviderAccountId,
) -> StoreResult<ProviderAccountRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM provider_accounts WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "provider-account",
        id: id.to_string(),
    })
}

fn load_provider_model(connection: &Connection, id: &str) -> StoreResult<ProviderModelRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM provider_models WHERE id = ?1",
        params![id],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "provider-model",
        id: id.to_string(),
    })
}

fn load_provider_session(
    connection: &Connection,
    id: &ProviderSessionId,
) -> StoreResult<ProviderSessionRecord> {
    query_one_json(
        connection,
        "SELECT record_json FROM provider_sessions WHERE id = ?1",
        params![id.as_str()],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "provider-session",
        id: id.to_string(),
    })
}

fn load_cancellation_token(
    connection: &Connection,
    token_id: &str,
) -> StoreResult<CancellationTokenRef> {
    query_one_json(
        connection,
        "SELECT token_json FROM cancellation_tokens WHERE id = ?1",
        params![token_id],
    )?
    .ok_or_else(|| StoreError::NotFound {
        entity: "cancellation-token",
        id: token_id.to_string(),
    })
}

fn insert_project(transaction: &Transaction<'_>, record: &ProjectRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO projects (id, name, root_path, default_branch, settings_json, record_json, created_at, archived_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            record.id.as_str(),
            record.name,
            record.root_path,
            record.default_branch,
            serde_json::to_string(&record.settings)?,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            opt_to_millis(record.archived_at),
        ],
    )?;
    Ok(())
}

fn insert_thread(transaction: &Transaction<'_>, record: &ThreadRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO threads (id, project_id, title, status, created_by_actor, record_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            record.id.as_str(),
            record.project_id.as_str(),
            record.title,
            enum_string(&record.status, "thread status")?,
            record.created_by_actor,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            to_millis(record.updated_at),
        ],
    )?;
    Ok(())
}

fn insert_agent(transaction: &Transaction<'_>, record: &AgentRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO agents (id, name, role, instructions_ref, capability_policy_json, model_policy_json, record_json, version, enabled)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.id,
            record.name,
            record.role,
            record.instructions_ref,
            serde_json::to_string(&record.capability_policy)?,
            serde_json::to_string(&record.model_policy)?,
            serde_json::to_string(record)?,
            record.version as i64,
            record.enabled,
        ],
    )?;
    Ok(())
}

fn insert_task(transaction: &Transaction<'_>, record: &TaskRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO tasks (
            id, project_id, thread_id, parent_task_id, title, instructions, status, priority,
            isolation_mode, worktree_id, active_worker_id, attempt, blocked_reason,
            review_policy_json, budget_policy_json, record_json, created_at, updated_at, version
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params_from_iter(task_params(record)?),
    )?;
    Ok(())
}

fn update_task(transaction: &Transaction<'_>, record: &TaskRecord) -> StoreResult<()> {
    transaction.execute(
        "UPDATE tasks SET
            project_id = ?2, thread_id = ?3, parent_task_id = ?4, title = ?5, instructions = ?6,
            status = ?7, priority = ?8, isolation_mode = ?9, worktree_id = ?10,
            active_worker_id = ?11, attempt = ?12, blocked_reason = ?13, review_policy_json = ?14,
            budget_policy_json = ?15, record_json = ?16, created_at = ?17, updated_at = ?18,
            version = ?19
         WHERE id = ?1",
        params_from_iter(task_params(record)?),
    )?;
    Ok(())
}

fn task_params(record: &TaskRecord) -> StoreResult<Vec<SqlValue>> {
    Ok(vec![
        SqlValue::Text(record.id.to_string()),
        SqlValue::Text(record.project_id.to_string()),
        optional_text(record.thread_id.as_ref().map(ToString::to_string)),
        optional_text(record.parent_task_id.as_ref().map(ToString::to_string)),
        SqlValue::Text(record.title.clone()),
        SqlValue::Text(record.instructions.clone()),
        SqlValue::Text(enum_string(&record.status, "task status")?),
        SqlValue::Integer(record.priority),
        SqlValue::Text(enum_string(&record.isolation_mode, "isolation mode")?),
        optional_text(record.worktree_id.clone()),
        optional_text(record.active_worker_id.as_ref().map(ToString::to_string)),
        SqlValue::Integer(record.attempt as i64),
        optional_text(
            record
                .blocked_reason
                .as_ref()
                .map(|reason| enum_string(reason, "blocked reason"))
                .transpose()?,
        ),
        SqlValue::Text(serde_json::to_string(&record.review_policy)?),
        SqlValue::Text(serde_json::to_string(&record.budget_policy)?),
        SqlValue::Text(serde_json::to_string(record)?),
        SqlValue::Integer(to_millis(record.created_at)),
        SqlValue::Integer(to_millis(record.updated_at)),
        SqlValue::Integer(record.version as i64),
    ])
}

fn optional_text(value: Option<String>) -> SqlValue {
    value.map(SqlValue::Text).unwrap_or(SqlValue::Null)
}

fn insert_worker(transaction: &Transaction<'_>, record: &WorkerRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO workers (
            id, task_id, agent_id, parent_worker_id, runtime_session_id, generation, status,
            isolation_mode, lease_expires_at, heartbeat_at, last_meaningful_progress_at,
            started_at, finished_at, exit_summary, record_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            record.id.as_str(),
            record.task_id.as_str(),
            record.agent_id,
            record.parent_worker_id.as_ref().map(|id| id.as_str()),
            record.runtime_session_id,
            record.generation as i64,
            enum_string(&record.status, "worker status")?,
            enum_string(&record.isolation_mode, "isolation mode")?,
            opt_to_millis(record.lease_expires_at),
            opt_to_millis(record.heartbeat_at),
            opt_to_millis(record.last_meaningful_progress_at),
            opt_to_millis(record.started_at),
            opt_to_millis(record.finished_at),
            record.exit_summary,
            serde_json::to_string(record)?,
        ],
    )?;
    Ok(())
}

fn update_worker(transaction: &Transaction<'_>, record: &WorkerRecord) -> StoreResult<()> {
    transaction.execute(
        "UPDATE workers SET
            task_id = ?2, agent_id = ?3, parent_worker_id = ?4, runtime_session_id = ?5,
            generation = ?6, status = ?7, isolation_mode = ?8, lease_expires_at = ?9,
            heartbeat_at = ?10, last_meaningful_progress_at = ?11, started_at = ?12,
            finished_at = ?13, exit_summary = ?14, record_json = ?15
         WHERE id = ?1",
        params![
            record.id.as_str(),
            record.task_id.as_str(),
            record.agent_id,
            record.parent_worker_id.as_ref().map(|id| id.as_str()),
            record.runtime_session_id,
            record.generation as i64,
            enum_string(&record.status, "worker status")?,
            enum_string(&record.isolation_mode, "isolation mode")?,
            opt_to_millis(record.lease_expires_at),
            opt_to_millis(record.heartbeat_at),
            opt_to_millis(record.last_meaningful_progress_at),
            opt_to_millis(record.started_at),
            opt_to_millis(record.finished_at),
            record.exit_summary,
            serde_json::to_string(record)?,
        ],
    )?;
    Ok(())
}

fn insert_worktree(transaction: &Transaction<'_>, record: &WorktreeRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO worktrees (
            id, project_id, path, branch, base_revision, owner_task_id, status, record_json,
            created_at, removed_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            record.id,
            record.project_id.as_str(),
            record.path,
            record.branch,
            record.base_revision,
            record.owner_task_id.as_ref().map(|id| id.as_str()),
            enum_string(&record.status, "worktree status")?,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            opt_to_millis(record.removed_at),
        ],
    )?;
    Ok(())
}

fn update_worktree(transaction: &Transaction<'_>, record: &WorktreeRecord) -> StoreResult<()> {
    transaction.execute(
        "UPDATE worktrees SET
            project_id = ?2, path = ?3, branch = ?4, base_revision = ?5, owner_task_id = ?6,
            status = ?7, record_json = ?8, created_at = ?9, removed_at = ?10
         WHERE id = ?1",
        params![
            record.id,
            record.project_id.as_str(),
            record.path,
            record.branch,
            record.base_revision,
            record.owner_task_id.as_ref().map(|id| id.as_str()),
            enum_string(&record.status, "worktree status")?,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            opt_to_millis(record.removed_at),
        ],
    )?;
    Ok(())
}

fn insert_turn(transaction: &Transaction<'_>, record: &TurnRecord) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO turns (
            id, thread_id, task_id, worker_id, provider_session_id, actor_kind, actor_id,
            status, sequence, input_artifact_id, output_artifact_id, cancellation_reason,
            record_json, created_at, started_at, finished_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            record.id.as_str(),
            record.thread_id.as_ref().map(|id| id.as_str()),
            record.task_id.as_ref().map(|id| id.as_str()),
            record.worker_id.as_ref().map(|id| id.as_str()),
            record.provider_session_id.as_ref().map(|id| id.as_str()),
            record.actor_kind,
            record.actor_id,
            enum_string(&record.status, "turn status")?,
            record.sequence as i64,
            record.input_artifact_id,
            record.output_artifact_id,
            record.cancellation_reason,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            opt_to_millis(record.started_at),
            opt_to_millis(record.finished_at),
        ],
    )?;
    Ok(())
}

fn update_turn(transaction: &Transaction<'_>, record: &TurnRecord) -> StoreResult<()> {
    transaction.execute(
        "UPDATE turns SET
            thread_id = ?2, task_id = ?3, worker_id = ?4, provider_session_id = ?5,
            actor_kind = ?6, actor_id = ?7, status = ?8, sequence = ?9,
            input_artifact_id = ?10, output_artifact_id = ?11, cancellation_reason = ?12,
            record_json = ?13, created_at = ?14, started_at = ?15, finished_at = ?16
         WHERE id = ?1",
        params![
            record.id.as_str(),
            record.thread_id.as_ref().map(|id| id.as_str()),
            record.task_id.as_ref().map(|id| id.as_str()),
            record.worker_id.as_ref().map(|id| id.as_str()),
            record.provider_session_id.as_ref().map(|id| id.as_str()),
            record.actor_kind,
            record.actor_id,
            enum_string(&record.status, "turn status")?,
            record.sequence as i64,
            record.input_artifact_id,
            record.output_artifact_id,
            record.cancellation_reason,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
            opt_to_millis(record.started_at),
            opt_to_millis(record.finished_at),
        ],
    )?;
    Ok(())
}

fn insert_provider_account(
    transaction: &Transaction<'_>,
    record: &ProviderAccountRecord,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO provider_accounts (
            id, provider, label, base_url, secret_ref, enabled, metadata_json, record_json, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            record.id.as_str(),
            record.provider,
            record.label,
            record.base_url,
            record.secret_ref,
            record.enabled,
            serde_json::to_string(&record.metadata)?,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
        ],
    )?;
    Ok(())
}

fn insert_provider_model(
    transaction: &Transaction<'_>,
    record: &ProviderModelRecord,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO provider_models (
            id, account_id, provider_model_id, display_name, capabilities_json,
            pricing_version, enabled, record_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            record.id,
            record.account_id.as_str(),
            record.provider_model_id,
            record.display_name,
            serde_json::to_string(&record.capabilities)?,
            record.pricing_version,
            record.enabled,
            serde_json::to_string(record)?,
        ],
    )?;
    Ok(())
}

fn insert_provider_session(
    transaction: &Transaction<'_>,
    record: &ProviderSessionRecord,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO provider_sessions (
            id, account_id, provider_model_id, runtime_kind, external_session_id, status,
            record_json, opened_at, last_used_at, closed_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            record.id.as_str(),
            record.account_id.as_str(),
            record.provider_model_id,
            record.runtime_kind,
            record.external_session_id,
            enum_string(&record.status, "provider session status")?,
            serde_json::to_string(record)?,
            to_millis(record.opened_at),
            opt_to_millis(record.last_used_at),
            opt_to_millis(record.closed_at),
        ],
    )?;
    Ok(())
}

fn insert_usage_record(transaction: &Transaction<'_>, record: &UsageCostRecord) -> StoreResult<()> {
    let tokens = record.tokens.as_ref();
    transaction.execute(
        "INSERT INTO usage_records (
            id, provider_account_id, provider_session_id, turn_id, task_id, worker_id,
            provider, model, attempt, input_tokens, output_tokens, cached_input_tokens,
            reasoning_tokens, cost_micro_usd, cost_status, quota_json, pricing_version,
            timing_json, status, failure_class, idempotency_key, record_json, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23)",
        params![
            record.id,
            record.provider_account_id,
            record.provider_session_id,
            record.turn_id,
            record.task_id,
            record.worker_id,
            record.provider,
            record.model,
            record.attempt as i64,
            tokens.and_then(|tokens| tokens.input).map(|value| value as i64),
            tokens.and_then(|tokens| tokens.output).map(|value| value as i64),
            tokens.and_then(|tokens| tokens.cached_input).map(|value| value as i64),
            tokens.and_then(|tokens| tokens.reasoning).map(|value| value as i64),
            record.cost_micro_usd.map(|value| value as i64),
            enum_string(&record.cost_status, "cost status")?,
            record.quota.as_ref().map(serde_json::to_string).transpose()?,
            record.pricing_version,
            record.timing.as_ref().map(serde_json::to_string).transpose()?,
            enum_string(&record.status, "usage record status")?,
            record.failure_class,
            record.idempotency_key,
            serde_json::to_string(record)?,
            to_millis(record.created_at),
        ],
    )?;
    Ok(())
}

fn insert_artifact(
    transaction: &Transaction<'_>,
    project_id: &ProjectId,
    artifact_id: &str,
    evidence: &EvidenceReference,
) -> StoreResult<()> {
    let metadata = json!({
        "provenance": evidence.provenance,
        "sensitivity": evidence.sensitivity,
        "redaction": evidence.redaction,
        "retention": evidence.retention,
        "locator": evidence.locator,
        "additional": evidence.additional,
    });
    transaction.execute(
        "INSERT INTO artifacts (
            id, project_id, task_id, turn_id, worker_id, kind, uri, path, sha256,
            media_type, title, metadata_json, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            artifact_id,
            project_id.as_str(),
            evidence.task_id,
            evidence.turn_id,
            evidence.worker_id,
            enum_string(&evidence.kind, "evidence kind")?,
            evidence.locator.uri,
            evidence.locator.path,
            evidence.locator.sha256,
            evidence.locator.media_type,
            evidence
                .title
                .clone()
                .unwrap_or_else(|| "untitled evidence".to_string()),
            serde_json::to_string(&metadata)?,
            to_millis(evidence.created_at),
        ],
    )?;
    Ok(())
}

fn insert_evidence_reference(
    transaction: &Transaction<'_>,
    project_id: &ProjectId,
    artifact_id: &str,
    evidence: &EvidenceReference,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO evidence_references (
            id, artifact_id, project_id, task_id, turn_id, worker_id, kind,
            reference_json, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            evidence.id,
            artifact_id,
            project_id.as_str(),
            evidence.task_id,
            evidence.turn_id,
            evidence.worker_id,
            enum_string(&evidence.kind, "evidence kind")?,
            serde_json::to_string(evidence)?,
            to_millis(evidence.created_at),
        ],
    )?;
    Ok(())
}

fn insert_cancellation_token(
    transaction: &Transaction<'_>,
    token: &CancellationTokenRef,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO cancellation_tokens (
            id, target, target_id, generation, state, registered_at, expires_at,
            parent_token_id, token_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            token.id,
            enum_string(&token.target, "cancellation target")?,
            token.target_id,
            token.generation as i64,
            enum_string(&token.state, "cancellation token state")?,
            to_millis(token.registered_at),
            opt_to_millis(token.expires_at),
            token.parent_token_id,
            serde_json::to_string(token)?,
        ],
    )?;
    Ok(())
}

fn update_cancellation_token_state_row(
    transaction: &Transaction<'_>,
    token_id: &str,
    state: CancellationTokenState,
    reason: Option<CancellationReason>,
) -> StoreResult<()> {
    let mut token = load_cancellation_token(transaction, token_id)?;
    token.state = state;
    if let Some(reason) = reason {
        token.reason = Some(reason);
    }
    let changed = transaction.execute(
        "UPDATE cancellation_tokens
         SET state = ?2, token_json = ?3
         WHERE id = ?1",
        params![
            token_id,
            enum_string(&state, "cancellation token state")?,
            serde_json::to_string(&token)?,
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound {
            entity: "cancellation-token",
            id: token_id.to_string(),
        });
    }
    Ok(())
}

fn insert_cancellation_request(
    transaction: &Transaction<'_>,
    request: &CancellationRequest,
    resolved_token_id: Option<&str>,
) -> StoreResult<()> {
    transaction.execute(
        "INSERT INTO cancellation_requests (
            id, target, target_id, token_id, reason, requested_by_actor_json, requested_at,
            causation_id, correlation_id, cascade_to_children, request_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            request.id,
            enum_string(&request.target, "cancellation target")?,
            request.target_id,
            resolved_token_id.or(request.token_id.as_deref()),
            request
                .reason
                .as_ref()
                .map(|reason| enum_string(reason, "cancellation reason"))
                .transpose()?,
            serde_json::to_string(&request.requested_by)?,
            to_millis(request.requested_at),
            request.causation_id,
            request.correlation_id,
            request.cascade_to_children,
            serde_json::to_string(request)?,
        ],
    )?;
    Ok(())
}

fn find_cancellation_token(
    connection: &Connection,
    request: &CancellationRequest,
) -> StoreResult<Option<CancellationTokenRef>> {
    if let Some(token_id) = &request.token_id {
        let token: Option<CancellationTokenRef> = query_one_json(
            connection,
            "SELECT token_json FROM cancellation_tokens WHERE id = ?1",
            params![token_id],
        )?;
        if let Some(token) = token {
            if token.target == request.target && token.target_id == request.target_id {
                return Ok(Some(token));
            }
        }
        return Ok(None);
    }
    query_one_json(
        connection,
        "SELECT token_json FROM cancellation_tokens
         WHERE target = ?1 AND target_id = ?2
         ORDER BY generation DESC, registered_at DESC LIMIT 1",
        params![
            enum_string(&request.target, "cancellation target")?,
            request.target_id
        ],
    )
}

fn next_worker_generation(connection: &Connection, task_id: &TaskId) -> StoreResult<u64> {
    let generation = connection.query_row(
        "SELECT COALESCE(MAX(generation), 0) + 1 FROM workers WHERE task_id = ?1",
        params![task_id.as_str()],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(generation as u64)
}

fn has_active_worker(connection: &Connection, task_id: &TaskId) -> StoreResult<bool> {
    let count = connection.query_row(
        "SELECT COUNT(*) FROM workers
         WHERE task_id = ?1 AND status NOT IN ('cancelled', 'failed', 'completed')",
        params![task_id.as_str()],
        |row| row.get::<_, i64>(0),
    )?;
    Ok(count > 0)
}

fn clear_active_worker_if_current(
    transaction: &Transaction<'_>,
    task_id: &TaskId,
    worker_id: &WorkerId,
) -> StoreResult<()> {
    let mut task = load_task(transaction, task_id)?;
    if task.active_worker_id.as_ref() == Some(worker_id) {
        task.active_worker_id = None;
        task.updated_at = Utc::now();
        task.version += 1;
        update_task(transaction, &task)?;
    }
    Ok(())
}

fn next_turn_sequence(connection: &Connection, thread_id: Option<&ThreadId>) -> StoreResult<u64> {
    let sequence = if let Some(thread_id) = thread_id {
        connection.query_row(
            "SELECT COALESCE(MAX(sequence), 0) + 1 FROM turns WHERE thread_id = ?1",
            params![thread_id.as_str()],
            |row| row.get::<_, i64>(0),
        )?
    } else {
        connection.query_row(
            "SELECT COALESCE(MAX(sequence), 0) + 1 FROM turns",
            [],
            |row| row.get::<_, i64>(0),
        )?
    };
    Ok(sequence as u64)
}

fn parse_enum<T: DeserializeOwned>(text: &str, column: &'static str) -> StoreResult<T> {
    serde_json::from_value(Value::String(text.to_string())).map_err(|_| StoreError::InvalidEnum {
        column,
        value: text.to_string(),
    })
}

fn turn_lifecycle_event(
    turn_id: &str,
    status: TurnStatus,
    additional: BTreeMap<String, Value>,
) -> (&'static str, EventPayload) {
    let canonical_type = match status {
        TurnStatus::Streaming => Some("task.turn.started"),
        TurnStatus::Completed => Some("task.turn.completed"),
        TurnStatus::Cancelled => Some("task.turn.cancelled"),
        _ => None,
    };
    if let Some(event_type) = canonical_type {
        return (
            event_type,
            EventPayload::TurnLifecycle(TurnLifecyclePayload {
                turn_id: turn_id.to_string(),
                status,
                evidence_refs: None,
                additional,
            }),
        );
    }
    let mut fields = BTreeMap::new();
    fields.insert("turnId".to_string(), json!(turn_id));
    fields.insert("status".to_string(), json!(status));
    fields.extend(additional);
    ("turn.status.changed", object_payload(fields))
}

#[allow(clippy::too_many_arguments)]
fn insert_recovery_finding(
    transaction: &Transaction<'_>,
    project_id: Option<ProjectId>,
    task_id: Option<TaskId>,
    worker_id: Option<WorkerId>,
    turn_id: Option<TurnId>,
    kind: &str,
    state: RecoveryState,
    finding: &str,
    safe_retry: bool,
    details: Value,
    created_at: DateTime<Utc>,
    actor: &Actor,
) -> StoreResult<RecoveryFindingRecord> {
    let record = RecoveryFindingRecord {
        id: godmode_types::new_uuid_v7_string(),
        project_id,
        task_id,
        worker_id,
        turn_id,
        kind: kind.to_string(),
        state,
        finding: finding.to_string(),
        safe_retry,
        details,
        created_at,
        resolved_at: None,
    };
    transaction.execute(
        "INSERT INTO recovery_findings (
            id, project_id, task_id, worker_id, turn_id, kind, state, finding, safe_retry,
            details_json, record_json, created_at, resolved_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            record.id,
            record.project_id.as_ref().map(|id| id.as_str()),
            record.task_id.as_ref().map(|id| id.as_str()),
            record.worker_id.as_ref().map(|id| id.as_str()),
            record.turn_id.as_ref().map(|id| id.as_str()),
            record.kind,
            enum_string(&record.state, "recovery state")?,
            record.finding,
            record.safe_retry,
            serde_json::to_string(&record.details)?,
            serde_json::to_string(&record)?,
            to_millis(record.created_at),
            opt_to_millis(record.resolved_at),
        ],
    )?;
    append_fact(
        transaction,
        envelope(
            "recovery.finding.recorded",
            "recovery-finding",
            &record.id,
            record.project_id.as_ref().map(ToString::to_string),
            record.task_id.as_ref().map(ToString::to_string),
            record.worker_id.as_ref().map(ToString::to_string),
            record.turn_id.as_ref().map(ToString::to_string),
            actor,
            object_payload([
                ("findingId".to_string(), json!(record.id.clone())),
                ("kind".to_string(), json!(kind)),
                ("state".to_string(), json!(state)),
                ("safeRetry".to_string(), json!(safe_retry)),
            ]),
        ),
        audit_fact(
            actor,
            "recovery.finding.record",
            "recovery-finding",
            &record.id,
            finding,
        ),
    )?;
    Ok(record)
}

fn build_task_snapshot(
    connection: &Connection,
    task_id: &TaskId,
) -> StoreResult<TaskWorkerStateSnapshot> {
    let task = load_task(connection, task_id)?;
    let worktree = if let Some(worktree_id) = &task.worktree_id {
        let worktree = load_worktree(connection, worktree_id)?;
        Some(WorktreeSnapshot {
            id: worktree.id,
            path: worktree.path,
            branch: worktree.branch,
            base_revision: worktree.base_revision,
            status: worktree.status,
        })
    } else {
        query_one_json::<WorktreeRecord, _>(
            connection,
            "SELECT record_json FROM worktrees WHERE owner_task_id = ?1 ORDER BY created_at DESC LIMIT 1",
            params![task.id.as_str()],
        )?
        .map(|worktree| WorktreeSnapshot {
            id: worktree.id,
            path: worktree.path,
            branch: worktree.branch,
            base_revision: worktree.base_revision,
            status: worktree.status,
        })
    };

    let worker_record = if let Some(worker_id) = &task.active_worker_id {
        Some(load_worker(connection, worker_id)?)
    } else {
        query_one_json::<WorkerRecord, _>(
            connection,
            "SELECT record_json FROM workers
             WHERE task_id = ?1 AND status NOT IN ('cancelled', 'failed', 'completed')
             ORDER BY generation DESC LIMIT 1",
            params![task.id.as_str()],
        )?
    };
    let worker = worker_record.as_ref().map(|worker| WorkerSnapshot {
        id: worker.id.to_string(),
        task_id: worker.task_id.to_string(),
        agent_id: worker.agent_id.clone(),
        parent_worker_id: worker.parent_worker_id.as_ref().map(ToString::to_string),
        generation: Some(worker.generation),
        status: worker.status,
        lease_expires_at: worker.lease_expires_at,
        heartbeat_at: worker.heartbeat_at,
        last_meaningful_progress_at: worker.last_meaningful_progress_at,
        started_at: worker.started_at,
        finished_at: worker.finished_at,
        exit_summary: worker.exit_summary.clone(),
        additional: BTreeMap::new(),
    });

    let active_turn = query_one_json::<TurnRecord, _>(
        connection,
        "SELECT record_json FROM turns
         WHERE task_id = ?1 AND status IN ('created', 'queued', 'streaming', 'finalizing', 'cancelling')
         ORDER BY created_at DESC, sequence DESC LIMIT 1",
        params![task.id.as_str()],
    )?
    .map(|turn| {
        let cancellation = latest_turn_cancellation(connection, &turn).ok().flatten();
        ActiveTurnSnapshot {
            id: turn.id.to_string(),
            status: turn.status,
            provider_session_id: turn.provider_session_id.as_ref().map(ToString::to_string),
            cancellation: cancellation.clone(),
            cancellation_requested: cancellation.as_ref().map(|snapshot| snapshot.requested),
            additional: BTreeMap::new(),
        }
    });

    let recovery = query_one_json::<RecoveryFindingRecord, _>(
        connection,
        "SELECT record_json FROM recovery_findings
         WHERE task_id = ?1 AND resolved_at IS NULL
         ORDER BY created_at DESC LIMIT 1",
        params![task.id.as_str()],
    )?
    .map(|finding| RecoverySnapshot {
        state: Some(finding.state),
        finding: Some(finding.finding),
        safe_retry: Some(finding.safe_retry),
        additional: BTreeMap::new(),
    });

    let budget = build_budget_snapshot(connection, &task)?;
    let task_snapshot = TaskSnapshot {
        id: task.id.to_string(),
        thread_id: task.thread_id.as_ref().map(ToString::to_string),
        parent_task_id: task.parent_task_id.as_ref().map(ToString::to_string),
        title: Some(task.title.clone()),
        status: task.status,
        blocked_reason: task.blocked_reason,
        attempt: task.attempt,
        isolation_mode: task.isolation_mode,
        worktree,
        active_worker_id: task.active_worker_id.as_ref().map(ToString::to_string),
        budget,
        created_at: task.created_at,
        updated_at: task.updated_at,
        version: task.version,
        additional: BTreeMap::new(),
    };

    Ok(TaskWorkerStateSnapshot {
        schema_version: TaskWorkerStateSnapshot::VERSION,
        snapshot_at: Utc::now(),
        project_id: task.project_id.to_string(),
        task: task_snapshot,
        worker,
        active_turn,
        recovery,
        additional: BTreeMap::new(),
    })
}

fn build_budget_snapshot(
    connection: &Connection,
    task: &TaskRecord,
) -> StoreResult<Option<BudgetSnapshot>> {
    let hard_cap = task
        .budget_policy
        .get("hardCapMicroUsd")
        .and_then(Value::as_u64);
    let soft_cap = task
        .budget_policy
        .get("softCapMicroUsd")
        .and_then(Value::as_u64);
    let mut statement = connection
        .prepare("SELECT cost_micro_usd, cost_status FROM usage_records WHERE task_id = ?1")?;
    let rows = statement.query_map(params![task.id.as_str()], |row| {
        Ok((row.get::<_, Option<i64>>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut priced_micro_usd = 0_u64;
    let mut has_exactly_priced_records = false;
    let mut has_unpriced_or_inexact = false;
    let mut saw_unknown = false;
    let mut saw_quota = false;
    let mut saw_subscription = false;
    let mut saw_estimated = false;
    let mut saw_reported = false;
    for row in rows {
        let (cost, status_text) = row?;
        let status: CostStatus = parse_enum(&status_text, "cost status")?;
        match status {
            CostStatus::Reported => {
                saw_reported = true;
                if let Some(cost) = cost {
                    priced_micro_usd = priced_micro_usd.saturating_add(cost as u64);
                    has_exactly_priced_records = true;
                } else {
                    has_unpriced_or_inexact = true;
                }
            }
            CostStatus::Estimated => {
                saw_estimated = true;
                if let Some(cost) = cost {
                    priced_micro_usd = priced_micro_usd.saturating_add(cost as u64);
                    has_exactly_priced_records = true;
                } else {
                    has_unpriced_or_inexact = true;
                }
            }
            CostStatus::Unknown => {
                saw_unknown = true;
                has_unpriced_or_inexact = true;
            }
            CostStatus::Quota => {
                saw_quota = true;
                has_unpriced_or_inexact = true;
            }
            CostStatus::Subscription => {
                saw_subscription = true;
                has_unpriced_or_inexact = true;
            }
        }
    }
    let cost_status = if saw_unknown {
        Some(CostStatus::Unknown)
    } else if saw_quota {
        Some(CostStatus::Quota)
    } else if saw_subscription {
        Some(CostStatus::Subscription)
    } else if saw_estimated {
        Some(CostStatus::Estimated)
    } else if saw_reported {
        Some(CostStatus::Reported)
    } else {
        None
    };
    let spent = if has_unpriced_or_inexact || !has_exactly_priced_records {
        None
    } else {
        Some(priced_micro_usd)
    };
    if hard_cap.is_none() && soft_cap.is_none() && spent.is_none() && cost_status.is_none() {
        return Ok(None);
    }
    let mut additional = BTreeMap::new();
    if has_exactly_priced_records {
        additional.insert("pricedMicroUsdFloor".to_string(), json!(priced_micro_usd));
    }
    Ok(Some(BudgetSnapshot {
        hard_cap_micro_usd: hard_cap,
        soft_cap_micro_usd: soft_cap,
        spent_micro_usd: spent,
        cost_status,
        additional,
    }))
}

fn latest_turn_cancellation(
    connection: &Connection,
    turn: &TurnRecord,
) -> StoreResult<Option<TurnCancellationSnapshot>> {
    for (target, target_id) in [
        (CancellationTarget::Turn, turn.id.to_string()),
        (
            CancellationTarget::Worker,
            turn.worker_id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
        ),
        (
            CancellationTarget::Task,
            turn.task_id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
        ),
    ] {
        if target_id.is_empty() {
            continue;
        }
        let row: Option<(String, Option<String>, i64)> = connection
            .query_row(
                "SELECT target, reason, requested_at FROM cancellation_requests
                 WHERE target = ?1 AND target_id = ?2
                 ORDER BY requested_at DESC LIMIT 1",
                params![enum_string(&target, "cancellation target")?, target_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((target_text, reason, requested_at)) = row {
            return Ok(Some(TurnCancellationSnapshot {
                requested: true,
                target: Some(parse_enum(&target_text, "cancellation target")?),
                reason,
                requested_at: Some(from_millis(requested_at)?),
            }));
        }
    }
    Ok(None)
}
