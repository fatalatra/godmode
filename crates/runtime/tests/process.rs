use godmode_core::Redactor;
use godmode_runtime::{
    CheckProfile, CheckRunner, CheckStatus, ProcessCancellation, ProcessCleanupMode,
    ProcessCompletionKind, ProcessEvidenceContext, ProcessExecutionError, ProcessExecutionRequest,
    ProcessExecutor, ProcessProfile, RuntimeEvidenceStore,
};
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn user_cancel_control() -> ProcessCancellation {
    ProcessCancellation::user_cancel(CancellationToken::new())
}

fn shell_request(cwd: &Path, script: &str) -> ProcessExecutionRequest {
    ProcessExecutionRequest::new(
        ["/bin/sh", "-c", script],
        cwd,
        ProcessProfile::Custom("test-helper".to_string()),
    )
}

#[tokio::test]
async fn captures_stdout_stderr_and_nonzero_exit_without_erroring() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let outcome = executor
        .execute(
            shell_request(
                temp.path(),
                "printf stdout-text; printf stderr-text >&2; exit 7",
            ),
            user_cancel_control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.completion, ProcessCompletionKind::Exited);
    assert_eq!(outcome.exit_code, Some(7));
    assert!(!outcome.succeeded());
    assert_eq!(outcome.stdout.lossy_string(), "stdout-text");
    assert_eq!(outcome.stderr.lossy_string(), "stderr-text");
    assert!(!outcome.argv_digest.is_empty());
}

#[tokio::test]
async fn output_is_capped_while_total_bytes_are_counted() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let mut request = shell_request(
        temp.path(),
        "i=0; while [ $i -lt 200 ]; do printf X; i=$((i + 1)); done",
    );
    request.stdout_cap = 50;
    let outcome = executor
        .execute(request, user_cancel_control())
        .await
        .unwrap();
    assert_eq!(outcome.stdout.bytes.len(), 50);
    assert_eq!(outcome.stdout.total_bytes, 200);
    assert!(outcome.stdout.truncated);
}

#[tokio::test]
async fn timeout_terminates_process() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let request = shell_request(temp.path(), "sleep 5").with_timeout(Duration::from_millis(100));
    let outcome = executor
        .execute(request, user_cancel_control())
        .await
        .unwrap();
    assert_eq!(outcome.completion, ProcessCompletionKind::TimedOut);
    assert_eq!(
        outcome.termination_reason,
        Some(godmode_types::CancellationReason::Timeout)
    );
    assert!(outcome.duration_ms < 2000);
    assert_eq!(outcome.cleanup_mode, ProcessCleanupMode::UnixProcessGroup);
}

#[tokio::test]
async fn cancellation_token_terminates_process() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let token = CancellationToken::new();
    let control = ProcessCancellation::new(
        token.clone(),
        godmode_types::CancellationReason::BudgetHardCap,
    );
    let request = shell_request(temp.path(), "sleep 5");
    let handle = tokio::spawn(async move { executor.execute(request, control).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    token.cancel();
    let outcome = handle.await.unwrap().unwrap();
    assert_eq!(outcome.completion, ProcessCompletionKind::Cancelled);
    assert_eq!(
        outcome.termination_reason,
        Some(godmode_types::CancellationReason::BudgetHardCap)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn unix_timeout_kills_process_group_children() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let request = shell_request(temp.path(), "sleep 30 & echo child:$!; wait")
        .with_timeout(Duration::from_millis(150));
    let outcome = executor
        .execute(request, user_cancel_control())
        .await
        .unwrap();
    assert_eq!(outcome.completion, ProcessCompletionKind::TimedOut);
    let stdout = outcome.stdout.lossy_string();
    let pid: i32 = stdout
        .trim()
        .strip_prefix("child:")
        .unwrap()
        .parse()
        .unwrap();
    let mut reaped = false;
    for _ in 0..30 {
        let result = unsafe { libc::kill(pid, 0) };
        if result != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            reaped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(reaped, "child process {pid} survived process-group cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn unix_timeout_force_kills_group_members_that_ignore_sigterm() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let request = shell_request(
        temp.path(),
        "/bin/sh -c 'trap \"\" TERM; while true; do sleep 1; done' & echo child:$!; wait",
    )
    .with_timeout(Duration::from_millis(150));
    let outcome = executor
        .execute(request, user_cancel_control())
        .await
        .unwrap();
    assert_eq!(outcome.completion, ProcessCompletionKind::TimedOut);
    let pid: i32 = outcome
        .stdout
        .lossy_string()
        .trim()
        .strip_prefix("child:")
        .unwrap()
        .parse()
        .unwrap();
    let mut reaped = false;
    for _ in 0..30 {
        let result = unsafe { libc::kill(pid, 0) };
        if result != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            reaped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        reaped,
        "SIGTERM-ignoring child {pid} survived process-group cleanup"
    );
}

#[tokio::test]
async fn output_and_persisted_evidence_are_redacted() {
    let temp = tempfile::tempdir().unwrap();
    let evidence_root = temp.path().join("evidence");
    let redactor = Redactor::new().with_secret_value("exactly-secret-123456");
    let executor = ProcessExecutor::new()
        .with_evidence_store(RuntimeEvidenceStore::new(&evidence_root))
        .with_redactor(redactor);
    let outcome = executor
        .execute(
            shell_request(
                temp.path(),
                "printf 'token=sk-abcdefghijklmnopqrstuvwxyz exact=exactly-secret-123456 api_key=supersecretvalue123'",
            ),
            user_cancel_control(),
        )
        .await
        .unwrap();
    let inline = outcome.stdout.lossy_string();
    assert!(!inline.contains("sk-abcdefghijklmnopqrstuvwxyz"));
    assert!(!inline.contains("exactly-secret-123456"));
    assert!(!inline.contains("supersecretvalue123"));
    let evidence = outcome.stdout_evidence.unwrap();
    let path = evidence.locator.path.unwrap();
    let persisted = std::fs::read_to_string(path).unwrap();
    assert!(!persisted.contains("sk-abcdefghijklmnopqrstuvwxyz"));
    assert!(!persisted.contains("exactly-secret-123456"));
    assert!(!persisted.contains("supersecretvalue123"));
    assert_eq!(
        evidence.redaction.unwrap().state,
        godmode_types::RedactionState::Redacted
    );
}

#[tokio::test]
async fn explicit_environment_additions_are_passed_without_echoing_values_to_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let outcome = executor
        .execute(
            shell_request(temp.path(), "printf \"$GM_TEST_VALUE\"")
                .with_env("GM_TEST_VALUE", "visible-test-value"),
            user_cancel_control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.stdout.lossy_string(), "visible-test-value");
    assert_eq!(outcome.env_keys, vec!["GM_TEST_VALUE".to_string()]);
}

#[tokio::test]
async fn host_environment_is_filtered_unless_explicitly_added() {
    let temp = tempfile::tempdir().unwrap();
    let key = "GM_RUNTIME_TEST_SHOULD_NOT_LEAK";
    std::env::set_var(key, "host-secret-value");
    let outcome = ProcessExecutor::new()
        .execute(
            shell_request(temp.path(), "if [ -z \"$GM_RUNTIME_TEST_SHOULD_NOT_LEAK\" ]; then printf filtered; else printf leaked; fi"),
            user_cancel_control(),
        )
        .await
        .unwrap();
    std::env::remove_var(key);
    assert_eq!(outcome.stdout.lossy_string(), "filtered");

    let explicit = ProcessExecutor::new()
        .execute(
            shell_request(temp.path(), "printf \"$GM_RUNTIME_TEST_SHOULD_NOT_LEAK\"")
                .with_env(key, "explicit-value"),
            user_cancel_control(),
        )
        .await
        .unwrap();
    assert_eq!(explicit.stdout.lossy_string(), "explicit-value");
}

#[tokio::test]
async fn empty_argv_is_typed_invalid_input() {
    let temp = tempfile::tempdir().unwrap();
    let executor = ProcessExecutor::new();
    let request = ProcessExecutionRequest::new(
        std::iter::empty::<&str>(),
        temp.path(),
        ProcessProfile::ReadOnly,
    );
    let result = executor.execute(request, user_cancel_control()).await;
    assert!(matches!(
        result,
        Err(ProcessExecutionError::InvalidInput { field: "argv", .. })
    ));
}

#[tokio::test]
async fn check_runner_executes_named_profile_shape() {
    let temp = tempfile::tempdir().unwrap();
    let script = temp.path().join("check-helper.sh");
    std::fs::write(&script, "#!/bin/sh\nprintf check-ok\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = script.metadata().unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&script, permissions).unwrap();
    }
    let profile = CheckProfile::new(
        "helper-check",
        "helper check",
        [script.to_string_lossy().into_owned()],
        ProcessProfile::Test,
    );
    let evidence_root = temp.path().join("check-evidence");
    let runner = CheckRunner::new(
        ProcessExecutor::new().with_evidence_store(RuntimeEvidenceStore::new(evidence_root)),
    );
    let outcome = runner
        .run_with_context(
            &profile,
            temp.path(),
            ProcessEvidenceContext {
                task_id: Some("task-check-test".to_string()),
                ..ProcessEvidenceContext::default()
            },
            user_cancel_control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.status, CheckStatus::Passed);
    assert_eq!(outcome.attempts, 1);
    assert_eq!(outcome.process.stdout.lossy_string(), "check-ok");
    let evidence = outcome.process.stdout_evidence.as_ref().unwrap();
    assert_eq!(evidence.task_id.as_deref(), Some("task-check-test"));
    assert_eq!(evidence.kind, godmode_types::EvidenceKind::CheckOutput);
    assert!(outcome.evidence_refs.contains(&evidence.id));
    assert!(outcome.evidence_complete);
}

#[test]
fn built_in_check_profiles_use_explicit_argv() {
    assert_eq!(
        CheckProfile::cargo_fmt_check().argv,
        vec!["cargo", "fmt", "--check"]
    );
    assert_eq!(
        CheckProfile::cargo_test_workspace().argv,
        vec!["cargo", "test", "--workspace"]
    );
    assert_eq!(
        CheckProfile::npm_typecheck().argv,
        vec!["npm", "run", "typecheck"]
    );
    assert_eq!(CheckProfile::npm_build().argv, vec!["npm", "run", "build"]);
}
