use chrono::{DateTime, Utc};
use godmode_types::{
    EvidenceReference, IsolationMode, ProjectId, ProviderAccountId, ProviderSessionId,
    RecoveryState, TaskBlockedReason, TaskId, TaskStatus, TaskWorkerStateSnapshot, ThreadId,
    TurnId, TurnStatus, WorkerId, WorkerStatus, WorktreeStatus,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: ProjectId,
    pub name: String,
    pub root_path: String,
    pub default_branch: String,
    pub settings: Value,
    pub created_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    Active,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadRecord {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub title: String,
    pub status: ThreadStatus,
    pub created_by_actor: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: TaskId,
    pub project_id: ProjectId,
    pub thread_id: Option<ThreadId>,
    pub parent_task_id: Option<TaskId>,
    pub title: String,
    pub instructions: String,
    pub status: TaskStatus,
    pub priority: i64,
    pub isolation_mode: IsolationMode,
    pub worktree_id: Option<String>,
    pub active_worker_id: Option<WorkerId>,
    pub attempt: u64,
    pub blocked_reason: Option<TaskBlockedReason>,
    pub review_policy: Value,
    pub budget_policy: Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub version: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentRecord {
    pub id: String,
    pub name: String,
    pub role: String,
    pub instructions_ref: String,
    pub capability_policy: Value,
    pub model_policy: Value,
    pub version: u64,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerRecord {
    pub id: WorkerId,
    pub task_id: TaskId,
    pub agent_id: String,
    pub parent_worker_id: Option<WorkerId>,
    pub runtime_session_id: Option<String>,
    pub generation: u64,
    pub status: WorkerStatus,
    pub isolation_mode: IsolationMode,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub heartbeat_at: Option<DateTime<Utc>>,
    pub last_meaningful_progress_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub exit_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnRecord {
    pub id: TurnId,
    pub thread_id: Option<ThreadId>,
    pub task_id: Option<TaskId>,
    pub worker_id: Option<WorkerId>,
    pub provider_session_id: Option<ProviderSessionId>,
    pub actor_kind: String,
    pub actor_id: String,
    pub status: TurnStatus,
    pub sequence: u64,
    pub input_artifact_id: Option<String>,
    pub output_artifact_id: Option<String>,
    pub cancellation_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeRecord {
    pub id: String,
    pub project_id: ProjectId,
    pub path: String,
    pub branch: String,
    pub base_revision: String,
    pub owner_task_id: Option<TaskId>,
    pub status: WorktreeStatus,
    pub created_at: DateTime<Utc>,
    pub removed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderAccountRecord {
    pub id: ProviderAccountId,
    pub provider: String,
    pub label: String,
    pub base_url: String,
    pub secret_ref: Option<String>,
    pub enabled: bool,
    pub metadata: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderModelRecord {
    pub id: String,
    pub account_id: ProviderAccountId,
    pub provider_model_id: String,
    pub display_name: String,
    pub capabilities: Value,
    pub pricing_version: Option<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderSessionStatus {
    Connecting,
    Ready,
    Degraded,
    Closing,
    Closed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderSessionRecord {
    pub id: ProviderSessionId,
    pub account_id: ProviderAccountId,
    pub provider_model_id: String,
    pub runtime_kind: String,
    pub external_session_id: Option<String>,
    pub status: ProviderSessionStatus,
    pub opened_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryFindingRecord {
    pub id: String,
    pub project_id: Option<ProjectId>,
    pub task_id: Option<TaskId>,
    pub worker_id: Option<WorkerId>,
    pub turn_id: Option<TurnId>,
    pub kind: String,
    pub state: RecoveryState,
    pub finding: String,
    pub safe_retry: bool,
    pub details: Value,
    pub created_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttachedEvidence {
    pub artifact_id: String,
    pub evidence: EvidenceReference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectStateSnapshot {
    pub project: ProjectRecord,
    pub threads: Vec<ThreadRecord>,
    pub tasks: Vec<TaskWorkerStateSnapshot>,
    pub recovery_findings: Vec<RecoveryFindingRecord>,
    pub latest_event_sequence: u64,
    pub latest_audit_sequence: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecordOutcome {
    pub id: String,
    pub inserted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancellationOutcome {
    pub request_id: String,
    pub token_id: String,
    pub generation: u64,
    pub live_token_reached: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    pub workers_marked_lost: u64,
    pub turns_marked_failed: u64,
    pub tasks_marked_blocked: u64,
    pub worktrees_quarantined: u64,
    pub cancellation_tokens_expired: u64,
    pub findings_recorded: u64,
}
