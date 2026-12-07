use godmode_orchestrator::{LifecycleOutcome, LifecycleTurnInput, TurnOrchestrator};
use godmode_providers::{MockProvider, MockScenario, ProviderRegistry};
use godmode_runtime::TurnRuntime;
use godmode_store::SqliteStore;
use godmode_types::{CancellationReason, CostStatus, TurnStatus};
use std::sync::Arc;
use std::time::Duration;

fn input(root: &str, cap: Option<u64>) -> LifecycleTurnInput {
    LifecycleTurnInput {
        project_root: root.to_string(),
        project_name: "p0".to_string(),
        task_title: "provider lifecycle".to_string(),
        prompt: "write a trustworthy implementation".to_string(),
        provider_id: "mock".to_string(),
        model_id: "mock-small".to_string(),
        hard_cap_micro_usd: cap,
        preflight_estimate_micro_usd: 1,
    }
}

fn orchestrator(db: &std::path::Path, scenario: MockScenario, delay_ms: u64) -> TurnOrchestrator {
    let mut registry = ProviderRegistry::new();
    registry
        .register(Arc::new(MockProvider::with_scenario(
            "mock",
            Duration::from_millis(delay_ms),
            scenario,
        )))
        .unwrap();
    TurnOrchestrator::open(db, TurnRuntime::new(Arc::new(registry))).unwrap()
}

#[tokio::test]
async fn happy_path_completion_persists_usage_cost_and_stream_journal() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("happy.db");
    let orchestrator = orchestrator(&db, MockScenario::Success, 1);
    let result = orchestrator
        .run_lifecycle_turn(input("/tmp/p0-happy", Some(1_000_000)))
        .await
        .unwrap();
    assert_eq!(result.outcome, LifecycleOutcome::Completed);
    let snapshot = orchestrator.store().task_snapshot(&result.task_id).unwrap();
    assert_eq!(snapshot.task.status, godmode_types::TaskStatus::Running);
    let budget = snapshot.task.budget.unwrap();
    assert!(budget.spent_micro_usd.unwrap() > 0);
    assert_eq!(budget.cost_status, Some(CostStatus::Estimated));
    let events = orchestrator.store().list_events(None, 0, 10_000).unwrap();
    assert!(events
        .iter()
        .any(|event| event.event_type == "provider.stream.event"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "task.turn.completed"));
    assert!(orchestrator.store().verify_audit_chain().unwrap());
    assert_eq!(
        orchestrator
            .store()
            .get_turn(&result.turn_id)
            .unwrap()
            .status,
        TurnStatus::Completed
    );
}

#[tokio::test]
async fn budget_hard_cap_cancels_with_exact_reason_end_to_end() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("budget.db");
    let orchestrator = orchestrator(&db, MockScenario::Success, 5);
    let result = orchestrator
        .run_lifecycle_turn(input("/tmp/p0-budget", Some(10)))
        .await
        .unwrap();
    assert_eq!(
        result.outcome,
        LifecycleOutcome::Cancelled(CancellationReason::BudgetHardCap)
    );
    assert_eq!(
        orchestrator
            .store()
            .get_turn(&result.turn_id)
            .unwrap()
            .status,
        TurnStatus::Cancelled
    );
    let events = orchestrator.store().list_events(None, 0, 10_000).unwrap();
    assert!(events.iter().any(|event| {
        match &event.payload {
            godmode_types::EventPayload::Object(fields) => {
                fields
                    .get("providerStreamEvent")
                    .and_then(|stream| stream.get("payload"))
                    .and_then(|payload| payload.get("reason"))
                    .and_then(|reason| reason.as_str())
                    == Some("budget-hard-cap")
            }
            _ => false,
        }
    }));
    let reader = SqliteStore::open_reader(&db).unwrap();
    let reason: String = reader
        .query_row(
            "SELECT reason FROM cancellation_requests ORDER BY requested_at DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reason, "budget-hard-cap");
}

#[tokio::test]
async fn user_cancel_reaches_runtime_and_durable_cancellation_record() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("user-cancel.db");
    let orchestrator = Arc::new(orchestrator(&db, MockScenario::Success, 25));
    let running = Arc::clone(&orchestrator);
    let future = tokio::spawn(async move {
        running
            .run_lifecycle_turn(input("/tmp/p0-user-cancel", Some(1_000_000)))
            .await
    });
    let mut turn_id = None;
    for _ in 0..30 {
        let reader = SqliteStore::open_reader(&db).unwrap();
        if let Ok(id) = reader.query_row(
            "SELECT id FROM turns ORDER BY created_at DESC LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        ) {
            turn_id = Some(id);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let turn_id = godmode_types::TurnId::from_string(turn_id.expect("turn persisted"));
    orchestrator
        .cancel_turn(&turn_id, CancellationReason::UserCancel)
        .unwrap();
    let result = future.await.unwrap().unwrap();
    assert_eq!(
        result.outcome,
        LifecycleOutcome::Cancelled(CancellationReason::UserCancel)
    );
    let reader = SqliteStore::open_reader(&db).unwrap();
    let reason: String = reader
        .query_row(
            "SELECT reason FROM cancellation_requests ORDER BY requested_at DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(reason, "user-cancel");
}

#[tokio::test]
async fn crash_recovery_projection_surfaces_streaming_turn_with_generation() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("recovery.db");
    let turn_id = {
        let orchestrator = orchestrator(&db, MockScenario::Success, 30);
        let future = orchestrator.run_lifecycle_turn(input("/tmp/p0-recovery", Some(1_000_000)));
        let timed_out = tokio::time::timeout(Duration::from_millis(35), future).await;
        assert!(timed_out.is_err(), "test must drop the consumer mid-stream");
        let reader = SqliteStore::open_reader(&db).unwrap();
        reader
            .query_row(
                "SELECT id FROM turns ORDER BY created_at DESC LIMIT 1",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
    };
    let recovery = orchestrator(&db, MockScenario::Success, 1);
    let projection = recovery.recovery_projection().unwrap();
    assert!(projection
        .iter()
        .any(|item| item.turn_id == turn_id && item.generation == Some(1)));
}
