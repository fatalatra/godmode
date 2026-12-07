use godmode_agents::{
    CliAgentError, CliAgentRunStatus, CliAgentRuntimeBoundary, CliAgentRuntimeConfig,
    CliCapabilityState, CliInstallationStatus, HeadlessProbeRequest, SupervisedCliAgent,
};
use godmode_runtime::{ProcessCancellation, ProcessExecutor, RuntimeEvidenceStore};
use godmode_types::{CancellationReason, ProviderStreamPayload};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn write_executable(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = path.metadata().unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
    }
    path
}

fn config(executable: PathBuf) -> CliAgentRuntimeConfig {
    CliAgentRuntimeConfig {
        executable_override: Some(executable),
        ..CliAgentRuntimeConfig::default()
    }
}

fn control() -> ProcessCancellation {
    ProcessCancellation::new(CancellationToken::new(), CancellationReason::UserCancel)
}

fn claude_success_script() -> &'static str {
    r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf 'fake-claude 1.0.0\n'
  exit 0
fi
if [ "$1" = "--help" ]; then
  printf 'usage: claude -p prompt --output-format stream-json --resume --permission-mode\n'
  exit 0
fi
if [ "$1" = "-p" ]; then
  printf '%s\n' '{"type":"system","subtype":"init","session_id":"fake-session-1"}'
  printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hello from fake claude"}]}}'
  printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"fake-session-1","usage":{"input_tokens":12,"output_tokens":5}}'
  exit 0
fi
printf 'unexpected argv\n' >&2
exit 2
"#
}

fn codex_success_script() -> &'static str {
    r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  printf 'codex-cli fake 2.0.0\n'
  exit 0
fi
if [ "$1" = "--help" ]; then
  printf 'usage: codex exec --json prompt; codex exec resume --sandbox workspace-write\n'
  exit 0
fi
if [ "$1" = "exec" ]; then
  printf '%s\n' '{"type":"thread.started","thread_id":"thread-fake-1"}'
  printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"hello from fake codex"}}'
  printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":20,"cached_input_tokens":4,"output_tokens":7}}'
  exit 0
fi
exit 2
"#
}

#[tokio::test]
async fn claude_probe_detects_version_capabilities_and_maps_truthful_output() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(temp.path(), "claude", claude_success_script());
    let evidence_root = temp.path().join("evidence");
    let executor =
        ProcessExecutor::new().with_evidence_store(RuntimeEvidenceStore::new(evidence_root));
    let agent = SupervisedCliAgent::claude_code(executor).with_config(config(executable));

    let probe = agent.probe_installation().await.unwrap();
    assert_eq!(probe.status, CliInstallationStatus::Installed);
    assert_eq!(probe.version.as_deref(), Some("fake-claude 1.0.0"));
    assert_eq!(
        probe.capabilities.headless_one_shot,
        CliCapabilityState::Observed
    );
    assert_eq!(
        probe.capabilities.structured_jsonl_output,
        CliCapabilityState::Observed
    );

    let outcome = agent
        .run_headless_probe(
            HeadlessProbeRequest::new("test prompt", temp.path()),
            control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.status, CliAgentRunStatus::Completed);
    assert_eq!(
        outcome.external_session_id.as_deref(),
        Some("fake-session-1")
    );
    assert!(outcome.argv_redacted.iter().any(|arg| arg == "<prompt>"));
    assert!(!outcome.argv_redacted.iter().any(|arg| arg == "test prompt"));
    assert!(outcome.process.stdout_evidence.is_some());
    assert!(outcome.canonical_events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::MessageDelta(payload) if payload.text == "hello from fake claude"
    )));
    assert!(outcome.canonical_events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::Completed(payload)
            if payload.usage.as_ref().and_then(|usage| usage.tokens.as_ref()).and_then(|tokens| tokens.input) == Some(12)
    )));
    assert!(outcome
        .canonical_events
        .iter()
        .all(|event| event.provenance.untrusted_content));
    assert!(outcome
        .canonical_events
        .iter()
        .all(|event| event.validate_type_payload_alignment().is_ok()));
}

#[tokio::test]
async fn codex_shape_uses_exec_json_and_codex_event_mapping() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(temp.path(), "codex", codex_success_script());
    let agent = SupervisedCliAgent::codex(ProcessExecutor::new()).with_config(config(executable));

    let probe = agent.probe_installation().await.unwrap();
    assert_eq!(probe.status, CliInstallationStatus::Installed);
    assert_eq!(
        probe.capabilities.permission_or_sandbox_flags,
        CliCapabilityState::Observed
    );

    let outcome = agent
        .run_headless_probe(
            HeadlessProbeRequest::new("codex prompt", temp.path()),
            control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.status, CliAgentRunStatus::Completed);
    assert_eq!(outcome.argv_redacted[1], "exec");
    assert_eq!(
        outcome.external_session_id.as_deref(),
        Some("thread-fake-1")
    );
    assert!(outcome.canonical_events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::MessageDelta(payload) if payload.text == "hello from fake codex"
    )));
    assert!(outcome.canonical_events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::Completed(payload)
            if payload.usage.as_ref().and_then(|usage| usage.tokens.as_ref()).and_then(|tokens| tokens.cached_input) == Some(4)
    )));
}

#[tokio::test]
async fn malformed_jsonl_isolated_without_fabricated_events() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(
        temp.path(),
        "claude",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf 'fake\n'; exit 0; fi
if [ "$1" = "--help" ]; then printf '-p --output-format stream-json\n'; exit 0; fi
printf '%s\n' '{not-json'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"partial truth"}]}}'
exit 0
"#,
    );
    let agent =
        SupervisedCliAgent::claude_code(ProcessExecutor::new()).with_config(config(executable));
    let outcome = agent
        .run_headless_probe(HeadlessProbeRequest::new("prompt", temp.path()), control())
        .await
        .unwrap();
    assert_eq!(outcome.status, CliAgentRunStatus::MalformedOutput);
    assert_eq!(outcome.parse_warnings.len(), 1);
    assert_eq!(outcome.canonical_events.len(), 1);
    assert!(matches!(
        &outcome.canonical_events[0].payload,
        ProviderStreamPayload::MessageDelta(payload) if payload.text == "partial truth"
    ));
    assert!(!outcome
        .canonical_events
        .iter()
        .any(|event| matches!(event.payload, ProviderStreamPayload::Completed(_))));
}

#[tokio::test]
async fn cancellation_uses_canonical_reason_and_process_teardown() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(
        temp.path(),
        "claude",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf 'fake\n'; exit 0; fi
if [ "$1" = "--help" ]; then printf '-p --output-format stream-json\n'; exit 0; fi
sleep 30 &
wait
"#,
    );
    let agent =
        SupervisedCliAgent::claude_code(ProcessExecutor::new()).with_config(config(executable));
    let token = CancellationToken::new();
    let cancellation = ProcessCancellation::new(token.clone(), CancellationReason::BudgetHardCap);
    let handle = tokio::spawn(async move {
        agent
            .run_headless_probe(
                HeadlessProbeRequest::new("cancel me", temp.path()),
                cancellation,
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    token.cancel();
    let outcome = handle.await.unwrap().unwrap();
    assert_eq!(outcome.status, CliAgentRunStatus::Cancelled);
    assert_eq!(
        outcome.process.termination_reason,
        Some(CancellationReason::BudgetHardCap)
    );
    assert!(outcome
        .canonical_events
        .iter()
        .all(|event| !matches!(event.payload, ProviderStreamPayload::Cancelled(_))));
}

#[tokio::test]
async fn timeout_is_reported_with_canonical_timeout_reason() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(
        temp.path(),
        "codex",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf 'fake\n'; exit 0; fi
if [ "$1" = "--help" ]; then printf 'exec --json resume --sandbox\n'; exit 0; fi
sleep 5
"#,
    );
    let agent = SupervisedCliAgent::codex(ProcessExecutor::new()).with_config(config(executable));
    let outcome = agent
        .run_headless_probe(
            HeadlessProbeRequest::new("timeout", temp.path())
                .with_timeout(Duration::from_millis(100)),
            control(),
        )
        .await
        .unwrap();
    assert_eq!(outcome.status, CliAgentRunStatus::TimedOut);
    assert_eq!(
        outcome.process.termination_reason,
        Some(CancellationReason::Timeout)
    );
}

#[tokio::test]
async fn failed_version_probe_is_unverified_not_installed_or_capable() {
    let temp = tempfile::tempdir().unwrap();
    let executable = write_executable(
        temp.path(),
        "claude",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then exit 9; fi
if [ "$1" = "--help" ]; then exit 9; fi
exit 0
"#,
    );
    let agent =
        SupervisedCliAgent::claude_code(ProcessExecutor::new()).with_config(config(executable));
    let probe = agent.probe_installation().await.unwrap();
    assert_eq!(probe.status, CliInstallationStatus::Unverified);
    assert!(probe.version.is_none());
    assert_eq!(
        probe.capabilities.headless_one_shot,
        CliCapabilityState::Unknown
    );
    assert!(!probe.probe_warnings.is_empty());
}

#[tokio::test]
async fn missing_executable_is_reported_not_installed_without_spawning() {
    let temp = tempfile::tempdir().unwrap();
    let empty = temp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let agent = SupervisedCliAgent::claude_code(ProcessExecutor::new()).with_config(
        CliAgentRuntimeConfig {
            search_paths: Some(vec![empty]),
            ..CliAgentRuntimeConfig::default()
        },
    );
    let probe = agent.probe_installation().await.unwrap();
    assert_eq!(probe.status, CliInstallationStatus::NotInstalled);
    assert!(probe.resolved_path.is_none());
    let error = agent
        .run_headless_probe(HeadlessProbeRequest::new("x", temp.path()), control())
        .await
        .unwrap_err();
    assert!(matches!(error, CliAgentError::ExecutableMissing { .. }));
}
