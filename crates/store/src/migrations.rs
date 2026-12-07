use crate::error::{StoreError, StoreResult};
use rusqlite::{params, Connection, TransactionBehavior};

pub const LATEST_SCHEMA_VERSION: u64 = 1;

struct Migration {
    version: u64,
    name: &'static str,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "0001_p0_lifecycle_store",
    sql: INITIAL_SCHEMA_SQL,
}];

pub fn migrate(connection: &mut Connection) -> StoreResult<()> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        );",
    )?;
    let current: u64 = connection.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get::<_, i64>(0),
    )? as u64;
    if current > LATEST_SCHEMA_VERSION {
        return Err(StoreError::FutureSchemaVersion {
            found: current,
            supported: LATEST_SCHEMA_VERSION,
        });
    }

    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > current)
    {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(migration.sql)?;
        transaction.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            params![
                migration.version as i64,
                migration.name,
                chrono::Utc::now().timestamp_millis()
            ],
        )?;
        transaction.commit()?;
    }
    Ok(())
}

const INITIAL_SCHEMA_SQL: &str = r#"
CREATE TABLE projects (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    root_path TEXT NOT NULL UNIQUE,
    default_branch TEXT NOT NULL,
    settings_json TEXT NOT NULL,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    archived_at INTEGER
);

CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    title TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('active', 'archived')),
    created_by_actor TEXT NOT NULL,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX threads_project_idx ON threads(project_id, updated_at);

CREATE TABLE agents (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    role TEXT NOT NULL,
    instructions_ref TEXT NOT NULL,
    capability_policy_json TEXT NOT NULL,
    model_policy_json TEXT NOT NULL,
    record_json TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 0),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
);

CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    thread_id TEXT REFERENCES threads(id),
    parent_task_id TEXT REFERENCES tasks(id),
    title TEXT NOT NULL,
    instructions TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN (
        'draft', 'queued', 'provisioning', 'running', 'blocked',
        'review_pending', 'changes_requested', 'completed', 'failed', 'cancelled'
    )),
    priority INTEGER NOT NULL DEFAULT 0,
    isolation_mode TEXT NOT NULL CHECK (isolation_mode IN ('worktree', 'readonly', 'shared_checked')),
    worktree_id TEXT REFERENCES worktrees(id),
    active_worker_id TEXT REFERENCES workers(id),
    attempt INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    blocked_reason TEXT CHECK (blocked_reason IS NULL OR blocked_reason IN (
        'input-needed', 'permission-needed', 'dependency', 'provider', 'approval',
        'budget', 'conflict', 'recovery'
    )),
    review_policy_json TEXT NOT NULL,
    budget_policy_json TEXT NOT NULL,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 0)
);
CREATE INDEX tasks_project_status_idx ON tasks(project_id, status, updated_at);
CREATE INDEX tasks_thread_idx ON tasks(thread_id);

CREATE TABLE task_edges (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    predecessor_task_id TEXT NOT NULL REFERENCES tasks(id),
    successor_task_id TEXT NOT NULL REFERENCES tasks(id),
    kind TEXT NOT NULL CHECK (kind IN ('blocks', 'informs', 'reviews')),
    created_at INTEGER NOT NULL,
    CHECK (predecessor_task_id <> successor_task_id),
    UNIQUE(predecessor_task_id, successor_task_id, kind)
);

CREATE TABLE workers (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    agent_id TEXT NOT NULL REFERENCES agents(id),
    parent_worker_id TEXT REFERENCES workers(id),
    runtime_session_id TEXT,
    generation INTEGER NOT NULL CHECK (generation >= 1),
    status TEXT NOT NULL CHECK (status IN (
        'created', 'starting', 'running', 'waiting_input', 'completing',
        'stopping', 'cancelled', 'lost', 'failed', 'completed'
    )),
    isolation_mode TEXT NOT NULL CHECK (isolation_mode IN ('worktree', 'readonly', 'shared_checked')),
    lease_expires_at INTEGER,
    heartbeat_at INTEGER,
    last_meaningful_progress_at INTEGER,
    started_at INTEGER,
    finished_at INTEGER,
    exit_summary TEXT,
    record_json TEXT NOT NULL,
    UNIQUE(task_id, generation)
);
CREATE INDEX workers_task_status_idx ON workers(task_id, status);
CREATE INDEX workers_lease_idx ON workers(lease_expires_at) WHERE status IN ('created', 'starting', 'running', 'waiting_input', 'completing');

CREATE TABLE worktrees (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    path TEXT NOT NULL UNIQUE,
    branch TEXT NOT NULL,
    base_revision TEXT NOT NULL,
    owner_task_id TEXT UNIQUE REFERENCES tasks(id),
    status TEXT NOT NULL CHECK (status IN ('creating', 'active', 'quarantined', 'removing', 'removed', 'failed')),
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    removed_at INTEGER,
    UNIQUE(project_id, branch)
);
CREATE INDEX worktrees_owner_idx ON worktrees(owner_task_id);

CREATE TABLE provider_accounts (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    label TEXT NOT NULL,
    base_url TEXT NOT NULL,
    secret_ref TEXT CHECK (secret_ref IS NULL OR substr(secret_ref, 1, 17) = 'secret://godmode/'),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    metadata_json TEXT NOT NULL,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE provider_models (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES provider_accounts(id),
    provider_model_id TEXT NOT NULL,
    display_name TEXT NOT NULL,
    capabilities_json TEXT NOT NULL,
    pricing_version TEXT,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    record_json TEXT NOT NULL,
    UNIQUE(account_id, provider_model_id)
);

CREATE TABLE provider_sessions (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL REFERENCES provider_accounts(id),
    provider_model_id TEXT NOT NULL REFERENCES provider_models(id),
    runtime_kind TEXT NOT NULL,
    external_session_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('connecting', 'ready', 'degraded', 'closing', 'closed', 'failed')),
    record_json TEXT NOT NULL,
    opened_at INTEGER NOT NULL,
    last_used_at INTEGER,
    closed_at INTEGER
);
CREATE INDEX provider_sessions_account_idx ON provider_sessions(account_id, status);

CREATE TABLE turns (
    id TEXT PRIMARY KEY,
    thread_id TEXT REFERENCES threads(id),
    task_id TEXT REFERENCES tasks(id),
    worker_id TEXT REFERENCES workers(id),
    provider_session_id TEXT REFERENCES provider_sessions(id),
    actor_kind TEXT NOT NULL,
    actor_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN (
        'created', 'queued', 'streaming', 'finalizing', 'cancelling',
        'completed', 'failed', 'cancelled'
    )),
    sequence INTEGER NOT NULL CHECK (sequence >= 1),
    input_artifact_id TEXT REFERENCES artifacts(id),
    output_artifact_id TEXT REFERENCES artifacts(id),
    cancellation_reason TEXT,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    finished_at INTEGER
);
CREATE INDEX turns_thread_sequence_idx ON turns(thread_id, sequence);
CREATE INDEX turns_task_status_idx ON turns(task_id, status);

CREATE TABLE artifacts (
    id TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects(id),
    task_id TEXT REFERENCES tasks(id),
    turn_id TEXT REFERENCES turns(id),
    worker_id TEXT REFERENCES workers(id),
    kind TEXT NOT NULL,
    uri TEXT NOT NULL,
    path TEXT,
    sha256 TEXT,
    media_type TEXT,
    title TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX artifacts_project_idx ON artifacts(project_id, created_at);
CREATE INDEX artifacts_task_idx ON artifacts(task_id);

CREATE TABLE evidence_references (
    id TEXT PRIMARY KEY,
    artifact_id TEXT NOT NULL UNIQUE REFERENCES artifacts(id),
    project_id TEXT NOT NULL REFERENCES projects(id),
    task_id TEXT REFERENCES tasks(id),
    turn_id TEXT REFERENCES turns(id),
    worker_id TEXT REFERENCES workers(id),
    kind TEXT NOT NULL,
    reference_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX evidence_project_idx ON evidence_references(project_id, created_at);
CREATE INDEX evidence_task_idx ON evidence_references(task_id);

CREATE TABLE usage_records (
    id TEXT PRIMARY KEY,
    provider_account_id TEXT REFERENCES provider_accounts(id),
    provider_session_id TEXT REFERENCES provider_sessions(id),
    turn_id TEXT REFERENCES turns(id),
    task_id TEXT REFERENCES tasks(id),
    worker_id TEXT REFERENCES workers(id),
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    input_tokens INTEGER,
    output_tokens INTEGER,
    cached_input_tokens INTEGER,
    reasoning_tokens INTEGER,
    cost_micro_usd INTEGER CHECK (cost_micro_usd IS NULL OR cost_micro_usd >= 0),
    cost_status TEXT NOT NULL CHECK (cost_status IN ('reported', 'estimated', 'unknown', 'subscription', 'quota')),
    quota_json TEXT,
    pricing_version TEXT,
    timing_json TEXT,
    status TEXT NOT NULL CHECK (status IN ('completed', 'failed', 'cancelled')),
    failure_class TEXT,
    idempotency_key TEXT NOT NULL UNIQUE,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX usage_task_idx ON usage_records(task_id, created_at);
CREATE INDEX usage_turn_idx ON usage_records(turn_id);

CREATE TABLE domain_events (
    sequence INTEGER PRIMARY KEY CHECK (sequence >= 1),
    event_id TEXT NOT NULL UNIQUE,
    schema_version INTEGER NOT NULL,
    event_type TEXT NOT NULL,
    aggregate_type TEXT NOT NULL,
    aggregate_id TEXT NOT NULL,
    workspace_id TEXT,
    project_id TEXT,
    task_id TEXT,
    worker_id TEXT,
    turn_id TEXT,
    occurred_at INTEGER NOT NULL,
    actor_json TEXT NOT NULL,
    causation_id TEXT,
    correlation_id TEXT,
    payload_json TEXT NOT NULL,
    provenance_json TEXT NOT NULL,
    sensitivity TEXT NOT NULL,
    redaction_json TEXT,
    envelope_json TEXT NOT NULL
);
CREATE INDEX domain_events_project_sequence_idx ON domain_events(project_id, sequence);
CREATE INDEX domain_events_aggregate_idx ON domain_events(aggregate_type, aggregate_id, sequence);
CREATE INDEX domain_events_task_sequence_idx ON domain_events(task_id, sequence);

CREATE TRIGGER domain_events_append_only_update
BEFORE UPDATE ON domain_events
BEGIN
    SELECT RAISE(ABORT, 'domain_events is append-only');
END;
CREATE TRIGGER domain_events_append_only_delete
BEFORE DELETE ON domain_events
BEGIN
    SELECT RAISE(ABORT, 'domain_events is append-only');
END;

CREATE TABLE audit_events (
    sequence INTEGER PRIMARY KEY CHECK (sequence >= 1),
    audit_event_id TEXT NOT NULL UNIQUE,
    schema_version INTEGER NOT NULL,
    occurred_at INTEGER NOT NULL,
    actor_json TEXT NOT NULL,
    action TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    decision TEXT NOT NULL,
    reason TEXT NOT NULL,
    evidence_refs_json TEXT NOT NULL,
    sensitivity TEXT NOT NULL,
    prev_hash TEXT NOT NULL,
    entry_hash TEXT NOT NULL,
    audit_json TEXT NOT NULL
);
CREATE INDEX audit_events_target_idx ON audit_events(target_type, target_id, sequence);

CREATE TRIGGER audit_events_append_only_update
BEFORE UPDATE ON audit_events
BEGIN
    SELECT RAISE(ABORT, 'audit_events is append-only');
END;
CREATE TRIGGER audit_events_append_only_delete
BEFORE DELETE ON audit_events
BEGIN
    SELECT RAISE(ABORT, 'audit_events is append-only');
END;

CREATE TABLE checkpoints (
    id TEXT PRIMARY KEY,
    worktree_id TEXT NOT NULL REFERENCES worktrees(id),
    task_id TEXT REFERENCES tasks(id),
    kind TEXT NOT NULL CHECK (kind IN ('commit', 'patch', 'stash_ref')),
    revision TEXT,
    patch_artifact_id TEXT REFERENCES artifacts(id),
    status TEXT NOT NULL CHECK (status IN ('creating', 'active', 'restoring', 'restored', 'superseded', 'discarded', 'failed')),
    reason TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE cancellation_tokens (
    id TEXT PRIMARY KEY,
    target TEXT NOT NULL CHECK (target IN ('turn', 'worker', 'task', 'project')),
    target_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK (generation >= 1),
    state TEXT NOT NULL CHECK (state IN ('active', 'cancel-requested', 'cancelling', 'cancelled', 'completed', 'expired')),
    registered_at INTEGER NOT NULL,
    expires_at INTEGER,
    parent_token_id TEXT REFERENCES cancellation_tokens(id),
    token_json TEXT NOT NULL,
    UNIQUE(target, target_id, generation)
);
CREATE INDEX cancellation_tokens_target_idx ON cancellation_tokens(target, target_id, state);

CREATE TABLE cancellation_requests (
    id TEXT PRIMARY KEY,
    target TEXT NOT NULL CHECK (target IN ('turn', 'worker', 'task', 'project')),
    target_id TEXT NOT NULL,
    token_id TEXT REFERENCES cancellation_tokens(id),
    reason TEXT,
    requested_by_actor_json TEXT NOT NULL,
    requested_at INTEGER NOT NULL,
    causation_id TEXT,
    correlation_id TEXT,
    cascade_to_children INTEGER NOT NULL CHECK (cascade_to_children IN (0, 1)),
    request_json TEXT NOT NULL
);
CREATE INDEX cancellation_requests_target_idx ON cancellation_requests(target, target_id, requested_at);

CREATE TABLE recovery_findings (
    id TEXT PRIMARY KEY,
    project_id TEXT REFERENCES projects(id),
    task_id TEXT REFERENCES tasks(id),
    worker_id TEXT REFERENCES workers(id),
    turn_id TEXT REFERENCES turns(id),
    kind TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('none', 'reconciling', 'decision-required', 'quarantined')),
    finding TEXT NOT NULL,
    safe_retry INTEGER NOT NULL CHECK (safe_retry IN (0, 1)),
    details_json TEXT NOT NULL,
    record_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE INDEX recovery_findings_project_idx ON recovery_findings(project_id, created_at);
CREATE INDEX recovery_findings_task_idx ON recovery_findings(task_id, created_at);

CREATE TABLE review_gates (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    kind TEXT NOT NULL CHECK (kind IN ('verification', 'code_review', 'security_review', 'human_approval')),
    status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'passed', 'failed', 'waived', 'cancelled')),
    required INTEGER NOT NULL CHECK (required IN (0, 1)),
    review_task_id TEXT REFERENCES tasks(id),
    reviewer_worker_id TEXT REFERENCES workers(id),
    decision_artifact_id TEXT REFERENCES artifacts(id),
    decision_summary TEXT,
    created_at INTEGER NOT NULL,
    completed_at INTEGER
);

CREATE TABLE escalations (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id),
    worker_id TEXT REFERENCES workers(id),
    kind TEXT NOT NULL CHECK (kind IN ('input-needed', 'permission-needed', 'conflict-detected', 'budget-exceeded', 'review-failed', 'recovery-decision')),
    status TEXT NOT NULL CHECK (status IN ('open', 'answered', 'applied', 'superseded', 'cancelled')),
    question TEXT NOT NULL,
    options_json TEXT NOT NULL,
    answer TEXT,
    answer_actor TEXT,
    created_at INTEGER NOT NULL,
    resolved_at INTEGER
);

CREATE TABLE capability_grants (
    id TEXT PRIMARY KEY,
    subject_type TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    capability_json TEXT NOT NULL,
    scope_json TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('pending', 'active', 'denied', 'revoked', 'expired')),
    requested_by TEXT NOT NULL,
    approved_by TEXT,
    approval_evidence_artifact_id TEXT REFERENCES artifacts(id),
    expires_at INTEGER,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);

CREATE TABLE operation_journal (
    id TEXT PRIMARY KEY,
    task_id TEXT REFERENCES tasks(id),
    worker_id TEXT REFERENCES workers(id),
    operation_type TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('planned', 'dispatched', 'completed', 'failed', 'cancelled')),
    idempotency_key TEXT NOT NULL UNIQUE,
    request_artifact_id TEXT REFERENCES artifacts(id),
    result_artifact_id TEXT REFERENCES artifacts(id),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE INDEX operation_journal_task_idx ON operation_journal(task_id, status);
"#;
