use godmode_api::{
    CancelTurnCommand, CreateTaskCommand, OpenProjectCommand, StartTurnCommand, UsageQuery,
};
use godmode_app::GodmodeApp;
use godmode_providers::{MockProvider, MockScenario, ProviderRegistry};
use godmode_types::{TaskStatus, TurnStatus};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

fn registry(scenario: MockScenario, delay: Duration) -> ProviderRegistry {
    let mut registry = ProviderRegistry::new();
    registry
        .register(Arc::new(MockProvider::with_scenario(
            "mock", delay, scenario,
        )))
        .unwrap();
    registry
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fixture() -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let temp = TempDir::new().unwrap();
    let project = temp.path().join("project");
    std::fs::create_dir(&project).unwrap();
    git(&project, &["init", "-b", "main"]);
    git(
        &project,
        &["config", "user.email", "godmode-test@example.invalid"],
    );
    git(&project, &["config", "user.name", "godmode-test"]);
    std::fs::write(project.join("README.md"), "# fixture\n").unwrap();
    git(&project, &["add", "README.md"]);
    git(&project, &["commit", "-m", "initial"]);
    let db = temp.path().join("godmode.db");
    let evidence = temp.path().join("evidence");
    (temp, project, db, evidence)
}

async fn create_project_and_task(app: &GodmodeApp, project: &Path) -> (String, String) {
    let snapshot = app
        .open_project(OpenProjectCommand::current_or_explicit(
            Some(project.to_string_lossy().into_owned()),
            Some("fixture project".to_string()),
        ))
        .unwrap();
    let project_id = snapshot.project.id.to_string();
    let task = app
        .create_task(CreateTaskCommand::new(
            project_id.clone(),
            "vertical slice task",
            "prove create/run/cancel/reopen",
        ))
        .unwrap();
    (project_id, task.task.id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_run_persist_evidence_and_reopen_recovers() {
    let (_temp, project, db, evidence_root) = fixture();
    let app = GodmodeApp::open(
        &db,
        &evidence_root,
        registry(MockScenario::Success, Duration::from_millis(30)),
    )
    .unwrap();
    let (project_id, task_id) = create_project_and_task(&app, &project).await;
    let mut command = StartTurnCommand::mock(task_id.clone(), "implement the vertical slice");
    command.hard_cap_micro_usd = Some(1_000_000);

    let run = tokio::spawn({
        let app = app.clone();
        async move { app.run_turn_and_wait(command).await }
    });
    let mut wrote_change = false;
    for _ in 0..40 {
        if let Ok(snapshot) = app.task_snapshot(&task_id) {
            if let Some(worktree) = snapshot.task.worktree {
                std::fs::write(
                    PathBuf::from(worktree.path).join("mock-change.txt"),
                    "written during mock turn\n",
                )
                .unwrap();
                wrote_change = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        wrote_change,
        "worktree was provisioned before the mock stream completed"
    );
    let outcome = run.await.unwrap().unwrap();
    assert_eq!(outcome, godmode_orchestrator::LifecycleOutcome::Completed);

    let turn = app
        .store()
        .list_turns(&godmode_types::TaskId::from_string(task_id.clone()))
        .unwrap()[0]
        .clone();
    assert_eq!(turn.status, TurnStatus::Completed);
    let usage = app
        .list_usage(UsageQuery::for_project(project_id.clone()))
        .unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].provider, "mock");
    assert!(usage[0].cost_micro_usd.is_some());
    assert!(matches!(
        usage[0].cost_status,
        godmode_types::CostStatus::Estimated
    ));

    let evidence = app
        .store()
        .list_evidence_for_task(&godmode_types::TaskId::from_string(task_id.clone()))
        .unwrap();
    assert!(evidence
        .iter()
        .any(|item| item.kind == godmode_types::EvidenceKind::Patch));
    assert!(evidence
        .iter()
        .any(|item| item.kind == godmode_types::EvidenceKind::Diagnostic));
    assert!(evidence
        .iter()
        .all(|item| item.locator.uri.starts_with("artifact://")));

    let inspection = app
        .inspect_task_worktree(godmode_api::TaskWorktreeQuery::for_task(task_id.clone()))
        .unwrap()
        .unwrap();
    assert!(inspection.status.dirty);
    assert_eq!(inspection.diff.changed_files.len(), 1);

    let events = app.store().list_events(None, 0, 4096).unwrap();
    assert!(events
        .iter()
        .any(|event| event.event_type == "project.created"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "task.created"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "task.turn.started"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "provider.stream.event"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "usage.recorded"));
    assert!(events
        .iter()
        .any(|event| event.event_type == "artifact.recorded"));
    assert!(events
        .windows(2)
        .all(|pair| pair[0].sequence.unwrap() < pair[1].sequence.unwrap()));

    let before_reopen = app.task_snapshot(&task_id).unwrap();
    assert_eq!(before_reopen.task.status, TaskStatus::Running);
    drop(app);

    let reopened = GodmodeApp::open(
        &db,
        &evidence_root,
        registry(MockScenario::Success, Duration::from_millis(5)),
    )
    .unwrap();
    let recovery = reopened.startup_recovery();
    assert!(recovery.workers_marked_lost >= 1);
    let recovered = reopened.task_snapshot(&task_id).unwrap();
    assert!(recovered.recovery.is_some());
    assert!(recovered
        .worker
        .is_none_or(|worker| worker.status == godmode_types::WorkerStatus::Lost));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn user_cancel_reaches_mock_stream_and_terminal_durable_state() {
    let (_temp, project, db, evidence_root) = fixture();
    let app = GodmodeApp::open(
        &db,
        &evidence_root,
        registry(MockScenario::Success, Duration::from_millis(60)),
    )
    .unwrap();
    let (_project_id, task_id) = create_project_and_task(&app, &project).await;
    let queued = app
        .start_turn(StartTurnCommand::mock(
            task_id.clone(),
            "cancel this stream",
        ))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let outcome = app
        .cancel_turn(CancelTurnCommand::user(queued.id.to_string()))
        .unwrap();
    assert!(outcome.live_token_reached);

    let mut final_turn = None;
    for _ in 0..100 {
        let turn = app.store().get_turn(&queued.id).unwrap();
        if turn.status.is_terminal() {
            final_turn = Some(turn);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let final_turn = final_turn.expect("cancelled turn reaches a terminal state");
    assert_eq!(final_turn.status, TurnStatus::Cancelled);
    assert!(final_turn
        .cancellation_reason
        .as_deref()
        .unwrap_or_default()
        .contains("user-cancel"));

    let cancellation_events = app
        .store()
        .list_events(None, 0, 4096)
        .unwrap()
        .into_iter()
        .filter(|event| event.event_type == "cancellation.requested")
        .collect::<Vec<_>>();
    assert_eq!(cancellation_events.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interrupted_mock_stream_is_failed_not_completed() {
    let (_temp, project, db, evidence_root) = fixture();
    let app = GodmodeApp::open(
        &db,
        &evidence_root,
        registry(
            MockScenario::Interrupted { after_deltas: 1 },
            Duration::from_millis(5),
        ),
    )
    .unwrap();
    let (_project_id, task_id) = create_project_and_task(&app, &project).await;
    let outcome = app
        .run_turn_and_wait(StartTurnCommand::mock(task_id.clone(), "interrupt me"))
        .await
        .unwrap();
    assert_eq!(outcome, godmode_orchestrator::LifecycleOutcome::Failed);
    let turn = app
        .store()
        .list_turns(&godmode_types::TaskId::from_string(task_id))
        .unwrap()[0]
        .clone();
    assert_eq!(turn.status, TurnStatus::Failed);
}
