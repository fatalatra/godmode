use crate::process::{
    ProcessCancellation, ProcessCompletionKind, ProcessEvidenceContext, ProcessExecutionError,
    ProcessExecutionOutcome, ProcessExecutionRequest, ProcessExecutor, ProcessProfile,
};
use godmode_types::EvidenceKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckProfile {
    pub id: String,
    pub display_name: String,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub process_profile: ProcessProfile,
    pub timeout: Duration,
    pub stdout_cap: usize,
    pub stderr_cap: usize,
    pub expected_artifact_kinds: Vec<String>,
    pub parser_hint: Option<String>,
    pub retry_policy: CheckRetryPolicy,
}

impl CheckProfile {
    pub fn cargo_fmt_check() -> Self {
        Self::new(
            "cargo-fmt-check",
            "cargo fmt --check",
            ["cargo", "fmt", "--check"],
            ProcessProfile::ReadOnly,
        )
        .with_parser_hint("rustfmt-diff")
    }

    pub fn cargo_test_workspace() -> Self {
        Self::new(
            "cargo-test-workspace",
            "cargo test --workspace",
            ["cargo", "test", "--workspace"],
            ProcessProfile::Test,
        )
        .with_timeout(Duration::from_secs(600))
    }

    pub fn npm_typecheck() -> Self {
        Self::new(
            "npm-typecheck",
            "npm run typecheck",
            ["npm", "run", "typecheck"],
            ProcessProfile::Build,
        )
        .with_timeout(Duration::from_secs(300))
    }

    pub fn npm_build() -> Self {
        Self::new(
            "npm-build",
            "npm run build",
            ["npm", "run", "build"],
            ProcessProfile::Build,
        )
        .with_timeout(Duration::from_secs(600))
    }

    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        argv: impl IntoIterator<Item = impl Into<String>>,
        process_profile: ProcessProfile,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            argv: argv.into_iter().map(Into::into).collect(),
            env: BTreeMap::new(),
            process_profile,
            timeout: Duration::from_secs(120),
            stdout_cap: 64 * 1024,
            stderr_cap: 64 * 1024,
            expected_artifact_kinds: vec!["check-output".to_string(), "log".to_string()],
            parser_hint: None,
            retry_policy: CheckRetryPolicy::no_retry(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_parser_hint(mut self, hint: impl Into<String>) -> Self {
        self.parser_hint = Some(hint.into());
        self
    }

    pub fn with_output_caps(mut self, stdout_cap: usize, stderr_cap: usize) -> Self {
        self.stdout_cap = stdout_cap;
        self.stderr_cap = stderr_cap;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CheckRetryPolicy {
    pub max_attempts: u8,
}

impl CheckRetryPolicy {
    pub fn no_retry() -> Self {
        Self { max_attempts: 1 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckStatus {
    Passed,
    Failed,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct CheckRunOutcome {
    pub profile_id: String,
    pub status: CheckStatus,
    pub summary: String,
    pub process: ProcessExecutionOutcome,
    pub evidence_refs: Vec<String>,
    pub evidence_complete: bool,
    pub attempts: u8,
}

fn cancellation_reason_label(reason: godmode_types::CancellationReason) -> &'static str {
    match reason {
        godmode_types::CancellationReason::UserCancel => "user-cancel",
        godmode_types::CancellationReason::BudgetHardCap => "budget-hard-cap",
        godmode_types::CancellationReason::Timeout => "timeout",
        godmode_types::CancellationReason::Shutdown => "shutdown",
        godmode_types::CancellationReason::ProviderError => "provider-error",
        godmode_types::CancellationReason::Unknown => "unknown",
    }
}

pub struct CheckRunner {
    executor: ProcessExecutor,
}

impl CheckRunner {
    pub fn new(executor: ProcessExecutor) -> Self {
        Self { executor }
    }

    pub async fn run(
        &self,
        profile: &CheckProfile,
        cwd: impl Into<PathBuf>,
        cancellation: ProcessCancellation,
    ) -> Result<CheckRunOutcome, ProcessExecutionError> {
        self.run_with_context(
            profile,
            cwd,
            ProcessEvidenceContext::default(),
            cancellation,
        )
        .await
    }

    pub async fn run_with_context(
        &self,
        profile: &CheckProfile,
        cwd: impl Into<PathBuf>,
        evidence_context: ProcessEvidenceContext,
        cancellation: ProcessCancellation,
    ) -> Result<CheckRunOutcome, ProcessExecutionError> {
        let evidence_context = ProcessEvidenceContext {
            stdout_kind: EvidenceKind::CheckOutput,
            stderr_kind: EvidenceKind::CheckOutput,
            ..evidence_context
        };
        let mut request = ProcessExecutionRequest::new(
            profile.argv.clone(),
            cwd,
            profile.process_profile.clone(),
        )
        .with_timeout(profile.timeout)
        .with_output_caps(profile.stdout_cap, profile.stderr_cap)
        .with_evidence_context(evidence_context);
        request.env = profile.env.clone();
        let process = self.executor.execute(request, cancellation).await?;
        let status = match process.completion {
            ProcessCompletionKind::Exited if process.exit_code == Some(0) => CheckStatus::Passed,
            ProcessCompletionKind::Exited => CheckStatus::Failed,
            ProcessCompletionKind::TimedOut => CheckStatus::TimedOut,
            ProcessCompletionKind::Cancelled => CheckStatus::Cancelled,
        };
        let summary = match status {
            CheckStatus::Passed => "check passed with exit code 0".to_string(),
            CheckStatus::Failed => format!(
                "check failed with exit code {}",
                process
                    .exit_code
                    .map_or_else(|| "unknown".to_string(), |code| code.to_string())
            ),
            CheckStatus::TimedOut => "check timed out and was terminated".to_string(),
            CheckStatus::Cancelled => format!(
                "check was cancelled ({}) and terminated",
                process
                    .termination_reason
                    .map(cancellation_reason_label)
                    .unwrap_or("unknown")
            ),
        };
        let evidence_refs = process
            .stdout_evidence
            .iter()
            .chain(process.stderr_evidence.iter())
            .map(|reference| reference.id.clone())
            .collect();
        let evidence_complete = self.executor.evidence_capture_enabled()
            && process.stdout_evidence.is_some()
            && process.stderr_evidence.is_some();
        Ok(CheckRunOutcome {
            profile_id: profile.id.clone(),
            status,
            summary,
            process,
            evidence_refs,
            evidence_complete,
            attempts: 1,
        })
    }
}
