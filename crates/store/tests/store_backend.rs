use chrono::{Duration, Utc};
use godmode_core::{CancellationHandle, TaskCommand, TurnCommand, WorkerCommand};
use godmode_store::{
    CreateProjectInput, CreateTaskInput, CreateTurnInput, SqliteStore, StoreOptions,
    TaskTransitionInput,
};
use godmode_types::{
    Actor, ActorKind, CancellationRequest, CancellationTarget, CostStatus, EvidenceKind,
    EvidenceLocator, EvidenceReference, Provenance, ProvenanceSource, Sensitivity, TaskStatus,
    TurnStatus, UsageCostRecord, UsageRecordStatus, UsageTokens, WorkerStatus,
};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

fn actor() -> Actor {
    Actor::new(ActorKind::User, "user_test")
}

fn create_project(store: &SqliteStore, root: &str) -> godmode_store::ProjectRecord {
    store
        .create_project(CreateProjectInput::new("test-project", root), &actor())
        .unwrap()
}

fn create_task_fixture(
    store: &SqliteStore,
    root: &str,
) -> (
    godmode_store::ProjectRecord,
    godmode_store::ThreadRecord,
    godmode_store::AgentRecord,
    godmode_store::TaskRecord,
) {
    let project = create_project(store, root);
    let thread = store
        .create_thread(&project.id, "test thread", &actor())
        .unwrap();
    let agent = store
        .create_agent(
            "Implementer",
            "implementer",
            "artifact://instructions/implementer/v1",
            &actor(),
        )
        .unwrap();
    let mut input = CreateTaskInput::new(
        project.id.clone(),
        Some(thread.id.clone()),
        "trustworthy lifecycle",
    );
    input.instructions = "implement one persisted lifecycle".to_string();
    input.budget_policy = json!({
        "hardCapMicroUsd": 500_000,
        "softCapMicroUsd": 250_000,
    });
    let task = store.create_task(input, &actor()).unwrap();
    (project, thread, agent, task)
}

fn queue_task(store: &SqliteStore, task_id: &godmode_types::TaskId) {
    store
        .transition_task(
            task_id,
            TaskTransitionInput::new(TaskCommand::Queue),
            &actor(),
        )
        .unwrap();
}

fn usage_record(
    task_id: Option<String>,
    cost_micro_usd: Option<u64>,
    cost_status: CostStatus,
    key: &str,
) -> UsageCostRecord {
    UsageCostRecord {
        schema_version: UsageCostRecord::VERSION,
        id: format!("usage_{key}"),
        provider_account_id: None,
        provider_session_id: None,
        turn_id: None,
        task_id,
        worker_id: None,
        provider: "mock".to_string(),
        model: "mock-small".to_string(),
        attempt: 1,
        tokens: Some(UsageTokens {
            input: Some(100),
            output: Some(50),
            cached_input: Some(0),
            reasoning: None,
            additional: BTreeMap::new(),
        }),
        cost_micro_usd,
        cost_status,
        quota: None,
        pricing_version: Some("pricebook-test/v1".to_string()),
        timing: None,
        status: UsageRecordStatus::Completed,
        failure_class: None,
        idempotency_key: key.to_string(),
        created_at: Utc::now(),
        additional: BTreeMap::new(),
    }
}

#[test]
fn migrations_wal_foreign_keys_and_reopen_persist_project_task_state() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("godmode.db");
    {
        let store = SqliteStore::open(&db).unwrap();
        assert_eq!(store.journal_mode().unwrap().to_lowercase(), "wal");
        assert!(store.foreign_keys_enabled().unwrap());
        let (_project, _thread, _agent, task) = create_task_fixture(&store, "/tmp/project-a");
        queue_task(&store, &task.id);
        assert!(store.event_count().unwrap() >= 5);
        assert!(store.verify_audit_chain().unwrap());
        drop(store);
    }

    let reopened = SqliteStore::open(&db).unwrap();
    let project = reopened
        .open_project_by_path("/tmp/project-a")
        .unwrap()
        .expect("project survives reopen");
    let tasks = reopened.list_tasks(&project.id).unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, TaskStatus::Queued);
    let snapshot = reopened.project_state_snapshot(&project.id).unwrap();
    assert_eq!(snapshot.tasks.len(), 1);
    assert!(snapshot.latest_event_sequence >= 5);
    assert!(snapshot.latest_audit_sequence >= 5);

    let reader = SqliteStore::open_reader(&db).unwrap();
    for table in [
        "projects",
        "threads",
        "tasks",
        "workers",
        "turns",
        "provider_accounts",
        "provider_sessions",
        "usage_records",
        "artifacts",
        "evidence_references",
        "domain_events",
        "audit_events",
        "worktrees",
        "cancellation_tokens",
        "cancellation_requests",
        "recovery_findings",
    ] {
        let exists: i64 = reader
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "missing table {table}");
    }
}

#[test]
fn canonical_transitions_are_enforced_and_invalid_writes_roll_back() {
    let store = SqliteStore::in_memory().unwrap();
    let (_project, _thread, _agent, task) = create_task_fixture(&store, "/tmp/project-transitions");
    queue_task(&store, &task.id);
    let events_before = store.event_count().unwrap();
    let audits_before = store.audit_count().unwrap();

    let error = store
        .transition_task(
            &task.id,
            TaskTransitionInput::new(TaskCommand::PassReviewGates),
            &actor(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("invalid task transition"));
    assert_eq!(store.get_task(&task.id).unwrap().status, TaskStatus::Queued);
    assert_eq!(store.event_count().unwrap(), events_before);
    assert_eq!(store.audit_count().unwrap(), audits_before);

    for command in [
        TaskCommand::AcquireWorkerLease,
        TaskCommand::EnvironmentReady,
        TaskCommand::FinishImplementation,
        TaskCommand::PassReviewGates,
    ] {
        if command == TaskCommand::AcquireWorkerLease {
            // Direct task transitions do not create the required worker lease; use
            // admit_worker for that atomic operation in lifecycle tests.
            continue;
        }
        let result = store.transition_task(&task.id, TaskTransitionInput::new(command), &actor());
        if command == TaskCommand::EnvironmentReady {
            assert!(
                result.is_err(),
                "lease invariant cannot be bypassed while queued"
            );
            break;
        }
    }
}

#[test]
fn atomic_worker_admission_and_worker_turn_transitions_persist() {
    let store = SqliteStore::in_memory().unwrap();
    let (_project, _thread, agent, task) = create_task_fixture(&store, "/tmp/project-lifecycle");
    queue_task(&store, &task.id);
    let (task, worker) = store
        .admit_worker(
            &task.id,
            &agent.id,
            godmode_types::IsolationMode::Worktree,
            Utc::now() + Duration::minutes(5),
            &actor(),
        )
        .unwrap();
    assert_eq!(task.status, TaskStatus::Provisioning);
    assert_eq!(task.active_worker_id, Some(worker.id.clone()));
    assert_eq!(worker.status, WorkerStatus::Created);

    let worker = store
        .transition_worker(&worker.id, WorkerCommand::Start, None, &actor())
        .unwrap();
    assert_eq!(worker.status, WorkerStatus::Starting);
    let worker = store
        .transition_worker(&worker.id, WorkerCommand::MarkRunning, None, &actor())
        .unwrap();
    assert_eq!(worker.status, WorkerStatus::Running);

    let mut turn_input = CreateTurnInput::for_task(task.id.clone(), Some(worker.id.clone()));
    turn_input.thread_id = task.thread_id.clone();
    let turn = store.create_turn(turn_input, &actor()).unwrap();
    let turn = store
        .transition_turn(&turn.id, TurnCommand::Queue, None, &actor())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Queued);
    let turn = store
        .transition_turn(&turn.id, TurnCommand::StartStreaming, None, &actor())
        .unwrap();
    assert_eq!(turn.status, TurnStatus::Streaming);
    assert!(store
        .list_events(None, 0, 1000)
        .unwrap()
        .iter()
        .any(|event| event.event_type == "task.turn.started"));

    let invalid = store
        .transition_turn(&turn.id, TurnCommand::Complete, None, &actor())
        .unwrap_err();
    assert!(invalid.to_string().contains("invalid turn transition"));
    assert_eq!(
        store.get_turn(&turn.id).unwrap().status,
        TurnStatus::Streaming
    );
}

#[test]
fn events_are_monotonic_append_only_and_audit_chain_is_verifiable() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("events.db");
    let store = SqliteStore::open(&db).unwrap();
    let (_project, _thread, agent, task) = create_task_fixture(&store, "/tmp/project-events");
    queue_task(&store, &task.id);
    store
        .admit_worker(
            &task.id,
            &agent.id,
            godmode_types::IsolationMode::Worktree,
            Utc::now() + Duration::minutes(5),
            &actor(),
        )
        .unwrap();

    let events = store.list_events(None, 0, 1000).unwrap();
    assert!(events.len() >= 6);
    assert!(events
        .iter()
        .all(|event| event.sequence.is_some_and(|sequence| sequence >= 1)));
    let sequences: Vec<_> = events.iter().map(|event| event.sequence.unwrap()).collect();
    let mut sorted = sequences.clone();
    sorted.sort_unstable();
    assert_eq!(sequences, sorted);
    assert!(sorted.windows(2).all(|pair| pair[1] > pair[0]));
    assert!(store.verify_audit_chain().unwrap());
    drop(store);

    let mut connection = Connection::open(&db).unwrap();
    let update_result = connection.execute(
        "UPDATE domain_events SET payload_json = '{}' WHERE sequence = 1",
        [],
    );
    assert!(
        update_result.is_err(),
        "domain event UPDATE must be rejected"
    );
    let delete_result = connection.execute("DELETE FROM audit_events WHERE sequence = 1", []);
    assert!(delete_result.is_err(), "audit DELETE must be rejected");

    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let count: i64 = transaction
        .query_row("SELECT COUNT(*) FROM domain_events", [], |row| row.get(0))
        .unwrap();
    assert!(count >= 6);
    drop(transaction);
}

#[test]
fn usage_records_enforce_cost_semantics_idempotency_and_snapshot_budget() {
    let store = SqliteStore::in_memory().unwrap();
    let (_project, _thread, _agent, task) = create_task_fixture(&store, "/tmp/project-usage");
    let record = usage_record(
        Some(task.id.to_string()),
        Some(83_000),
        CostStatus::Estimated,
        "turn:test:attempt:1",
    );
    let outcome = store.record_usage(record.clone(), &actor()).unwrap();
    assert!(outcome.inserted);
    let duplicate = store.record_usage(record, &actor()).unwrap();
    assert!(!duplicate.inserted);

    let mut invalid = usage_record(
        Some(task.id.to_string()),
        None,
        CostStatus::Reported,
        "turn:test:attempt:2",
    );
    invalid.cost_micro_usd = None;
    assert!(store.record_usage(invalid, &actor()).is_err());

    let mut zero = usage_record(
        Some(task.id.to_string()),
        Some(0),
        CostStatus::Reported,
        "turn:test:attempt:zero",
    );
    zero.pricing_version = None;
    assert!(store.record_usage(zero.clone(), &actor()).is_err());
    zero.pricing_version = Some(godmode_types::LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION.to_string());
    zero.idempotency_key = "turn:test:attempt:zero-local".to_string();
    assert!(store.record_usage(zero, &actor()).is_ok());

    let snapshot = store.task_snapshot(&task.id).unwrap();
    let budget = snapshot.task.budget.expect("budget snapshot");
    assert_eq!(budget.spent_micro_usd, Some(83_000));
    assert_eq!(budget.cost_status, Some(CostStatus::Estimated));

    let unknown = usage_record(
        Some(task.id.to_string()),
        None,
        CostStatus::Unknown,
        "turn:test:attempt:3",
    );
    store.record_usage(unknown, &actor()).unwrap();
    let snapshot = store.task_snapshot(&task.id).unwrap();
    let budget = snapshot.task.budget.expect("budget snapshot");
    assert_eq!(budget.spent_micro_usd, None);
    assert_eq!(budget.cost_status, Some(CostStatus::Unknown));
}

#[test]
fn evidence_attachment_is_transactional_and_reference_based() {
    let store = SqliteStore::in_memory().unwrap();
    let (project, _thread, _agent, task) = create_task_fixture(&store, "/tmp/project-evidence");
    let evidence = EvidenceReference {
        schema_version: EvidenceReference::VERSION,
        id: "ev_test_diff".to_string(),
        kind: EvidenceKind::Diff,
        title: Some("task diff".to_string()),
        created_at: Utc::now(),
        task_id: Some(task.id.to_string()),
        turn_id: None,
        worker_id: None,
        locator: EvidenceLocator {
            uri: "artifact://evidence/ev_test_diff".to_string(),
            path: Some("artifacts/ev_test_diff.patch".to_string()),
            sha256: Some(
                "1111111111111111111111111111111111111111111111111111111111111111".to_string(),
            ),
            size_bytes: Some(42),
            media_type: Some("text/x-patch".to_string()),
        },
        provenance: Provenance::new(ProvenanceSource::Worker, true),
        sensitivity: Sensitivity::Internal,
        redaction: None,
        retention: None,
        additional: BTreeMap::new(),
    };
    let attached = store
        .attach_evidence(&project.id, evidence.clone(), &actor())
        .unwrap();
    assert_eq!(attached.evidence.id, "ev_test_diff");
    assert!(store
        .list_events(None, 0, 1000)
        .unwrap()
        .iter()
        .any(|event| event.event_type == "artifact.recorded"));

    let events_before = store.event_count().unwrap();
    let mut invalid = evidence;
    invalid.id = "ev_missing_task".to_string();
    invalid.task_id = Some(godmode_types::TaskId::new().to_string());
    assert!(store
        .attach_evidence(&project.id, invalid, &actor())
        .is_err());
    assert_eq!(store.event_count().unwrap(), events_before);
}

#[test]
fn registered_cancellation_reaches_live_token_and_is_durable() {
    let store = SqliteStore::in_memory().unwrap();
    let (_project, _thread, agent, task) = create_task_fixture(&store, "/tmp/project-cancel");
    queue_task(&store, &task.id);
    let (_, worker) = store
        .admit_worker(
            &task.id,
            &agent.id,
            godmode_types::IsolationMode::Worktree,
            Utc::now() + Duration::minutes(5),
            &actor(),
        )
        .unwrap();
    store
        .transition_worker(&worker.id, WorkerCommand::Start, None, &actor())
        .unwrap();
    store
        .transition_worker(&worker.id, WorkerCommand::MarkRunning, None, &actor())
        .unwrap();
    let turn = store
        .create_turn(
            CreateTurnInput::for_task(task.id.clone(), Some(worker.id.clone())),
            &actor(),
        )
        .unwrap();
    store
        .transition_turn(&turn.id, TurnCommand::Queue, None, &actor())
        .unwrap();
    store
        .transition_turn(&turn.id, TurnCommand::StartStreaming, None, &actor())
        .unwrap();

    let handle = store
        .register_new_cancellation_handle(CancellationTarget::Turn, turn.id.to_string())
        .unwrap();
    let registered_handle = handle.clone();
    let live_token = handle.cancellation_token();
    assert!(store
        .live_cancellation_token(CancellationTarget::Turn, turn.id.as_str(), Some(1))
        .is_some());

    let request = CancellationRequest {
        schema_version: CancellationRequest::VERSION,
        id: "cancel_req_test".to_string(),
        target: CancellationTarget::Turn,
        target_id: turn.id.to_string(),
        token_id: None,
        reason: Some(godmode_types::CancellationReason::UserCancel),
        requested_by: actor(),
        requested_at: Utc::now(),
        causation_id: None,
        correlation_id: None,
        cascade_to_children: false,
    };
    let outcome = store.request_cancellation(request, &actor()).unwrap();
    assert!(outcome.live_token_reached);
    assert!(live_token.is_cancelled());
    assert_eq!(
        registered_handle.reason(),
        Some(godmode_types::CancellationReason::UserCancel)
    );
    assert_eq!(
        registered_handle.state(),
        godmode_types::CancellationTokenState::CancelRequested
    );

    let snapshot = store.task_snapshot(&task.id).unwrap();
    let active_turn = snapshot
        .active_turn
        .expect("turn still active before terminal transition");
    assert_eq!(active_turn.cancellation_requested, Some(true));
    assert_eq!(
        active_turn
            .cancellation
            .and_then(|cancellation| cancellation.reason),
        Some("user-cancel".to_string())
    );
}

#[test]
fn startup_reconciliation_marks_lost_interrupted_and_expired_without_completing() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("recovery.db");
    let (task_id, worker_id, turn_id) = {
        let store = SqliteStore::open(&db).unwrap();
        let (_project, _thread, agent, task) = create_task_fixture(&store, "/tmp/project-recovery");
        queue_task(&store, &task.id);
        let (_, worker) = store
            .admit_worker(
                &task.id,
                &agent.id,
                godmode_types::IsolationMode::Worktree,
                Utc::now() + Duration::minutes(5),
                &actor(),
            )
            .unwrap();
        store
            .transition_worker(&worker.id, WorkerCommand::Start, None, &actor())
            .unwrap();
        store
            .transition_worker(&worker.id, WorkerCommand::MarkRunning, None, &actor())
            .unwrap();
        store
            .transition_task(
                &task.id,
                TaskTransitionInput::new(TaskCommand::EnvironmentReady),
                &actor(),
            )
            .unwrap();
        let turn = store
            .create_turn(
                CreateTurnInput::for_task(task.id.clone(), Some(worker.id.clone())),
                &actor(),
            )
            .unwrap();
        store
            .transition_turn(&turn.id, TurnCommand::Queue, None, &actor())
            .unwrap();
        store
            .transition_turn(&turn.id, TurnCommand::StartStreaming, None, &actor())
            .unwrap();
        let handle = CancellationHandle::new(CancellationTarget::Turn, turn.id.to_string(), 1);
        store.register_cancellation_handle(handle).unwrap();
        (task.id.clone(), worker.id.clone(), turn.id.clone())
    };

    let reopened = SqliteStore::open(&db).unwrap();
    let report = reopened.reconcile_startup_now().unwrap();
    assert_eq!(report.workers_marked_lost, 1);
    assert_eq!(report.turns_marked_failed, 1);
    assert_eq!(report.tasks_marked_blocked, 1);
    assert_eq!(report.cancellation_tokens_expired, 1);
    assert!(report.findings_recorded >= 2);

    assert_eq!(
        reopened.get_worker(&worker_id).unwrap().status,
        WorkerStatus::Lost
    );
    assert_eq!(
        reopened.get_turn(&turn_id).unwrap().status,
        TurnStatus::Failed
    );
    let task = reopened.get_task(&task_id).unwrap();
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(
        task.blocked_reason,
        Some(godmode_types::TaskBlockedReason::Recovery)
    );
    let snapshot = reopened.task_snapshot(&task_id).unwrap();
    assert_eq!(
        snapshot.recovery.and_then(|recovery| recovery.state),
        Some(godmode_types::RecoveryState::DecisionRequired)
    );
    assert!(reopened.verify_audit_chain().unwrap());

    let second = reopened.reconcile_startup_now().unwrap();
    assert_eq!(second.workers_marked_lost, 0);
    assert_eq!(second.turns_marked_failed, 0);
}

#[test]
fn provider_accounts_store_references_never_secret_material() {
    let store = SqliteStore::in_memory().unwrap();
    let invalid = store.create_provider_account(
        "openrouter",
        "personal",
        "https://openrouter.ai",
        Some("sk-live-secret-material".to_string()),
        json!({}),
        &actor(),
    );
    assert!(invalid.is_err());

    let account = store
        .create_provider_account(
            "openrouter",
            "personal",
            "https://openrouter.ai",
            Some("secret://godmode/provider/openrouter/personal".to_string()),
            json!({"organization": "local"}),
            &actor(),
        )
        .unwrap();
    let model = store
        .register_provider_model(
            &account.id,
            "openai/gpt-5",
            "GPT-5",
            json!({"streaming": true}),
            Some("pricebook-test/v1".to_string()),
            &actor(),
        )
        .unwrap();
    let session = store
        .open_provider_session(&account.id, &model.id, "direct_http", None, &actor())
        .unwrap();
    assert_eq!(
        session.status,
        godmode_store::ProviderSessionStatus::Connecting
    );
}

#[test]
fn one_writer_busy_timeout_and_wal_concurrent_readers_are_explicit() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("busy.db");
    let store = SqliteStore::open_with_options(
        &db,
        StoreOptions {
            busy_timeout: StdDuration::from_millis(50),
        },
    )
    .unwrap();
    create_project(&store, "/tmp/project-busy");

    let mut blocker = Connection::open(&db).unwrap();
    blocker.busy_timeout(StdDuration::from_millis(10)).unwrap();
    let blocking_tx = blocker
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    blocking_tx
        .execute(
            "INSERT INTO projects (id, name, root_path, default_branch, settings_json, record_json, created_at)
             VALUES ('blocking', 'blocking', '/tmp/blocking', 'main', '{}', '{}', 1)",
            [],
        )
        .unwrap();

    let db_for_readers = Arc::new(db.clone());
    let mut readers = Vec::new();
    for _ in 0..4 {
        let path = Arc::clone(&db_for_readers);
        readers.push(std::thread::spawn(move || {
            let reader = SqliteStore::open_reader(path.as_path()).unwrap();
            let count: i64 = reader
                .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
                .unwrap();
            assert_eq!(
                count, 1,
                "WAL reader sees committed snapshot while writer is held"
            );
        }));
    }
    for reader in readers {
        reader.join().unwrap();
    }

    let started = Instant::now();
    let result = store.create_project(
        CreateProjectInput::new("blocked-write", "/tmp/blocked-write"),
        &actor(),
    );
    assert!(
        result.is_err(),
        "external writer must make the one store writer busy"
    );
    assert!(started.elapsed() < StdDuration::from_secs(3));
    drop(blocking_tx);

    store
        .create_project(
            CreateProjectInput::new("after-write", "/tmp/after-write"),
            &actor(),
        )
        .unwrap();
}

#[test]
fn append_failure_after_state_update_rolls_back_whole_transaction() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("atomicity.db");
    let store = SqliteStore::open(&db).unwrap();
    let (_project, _thread, _agent, task) = create_task_fixture(&store, "/tmp/project-atomicity");
    let events_before = store.event_count().unwrap();
    let audits_before = store.audit_count().unwrap();

    let trigger_connection = Connection::open(&db).unwrap();
    trigger_connection
        .execute_batch(
            "CREATE TRIGGER fail_task_status_events
             BEFORE INSERT ON domain_events
             WHEN NEW.event_type = 'task.status.changed'
             BEGIN
               SELECT RAISE(ABORT, 'injected journal failure');
             END;",
        )
        .unwrap();
    let error = store
        .transition_task(
            &task.id,
            TaskTransitionInput::new(TaskCommand::Queue),
            &actor(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("injected journal failure"));
    assert_eq!(store.get_task(&task.id).unwrap().status, TaskStatus::Draft);
    assert_eq!(store.event_count().unwrap(), events_before);
    assert_eq!(store.audit_count().unwrap(), audits_before);
    trigger_connection
        .execute_batch("DROP TRIGGER fail_task_status_events")
        .unwrap();

    queue_task(&store, &task.id);
    assert_eq!(store.get_task(&task.id).unwrap().status, TaskStatus::Queued);
    assert!(store.event_count().unwrap() > events_before);
}
