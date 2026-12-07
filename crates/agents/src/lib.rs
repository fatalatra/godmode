mod parser;

use async_trait::async_trait;
use godmode_runtime::{
    ProcessCancellation, ProcessCompletionKind, ProcessEvidenceContext, ProcessExecutionError,
    ProcessExecutionOutcome, ProcessExecutionRequest, ProcessExecutor, ProcessProfile,
};
use godmode_types::{CancellationReason, ProviderSessionId, TurnId};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub use parser::{CliAgentKind, ParsedCliOutput};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliAgentDescriptor {
    pub runtime_id: String,
    pub display_name: String,
    pub executable_name: String,
    pub protocol_family: String,
    pub boundary_note: String,
}

impl CliAgentDescriptor {
    fn for_kind(kind: CliAgentKind) -> Self {
        match kind {
            CliAgentKind::ClaudeCode => Self {
                runtime_id: kind.runtime_id().to_string(),
                display_name: "Claude Code CLI".to_string(),
                executable_name: "claude".to_string(),
                protocol_family: "claude-stream-json-probe".to_string(),
                boundary_note: "subscription CLI agent runtime; not an HTTP ModelProvider"
                    .to_string(),
            },
            CliAgentKind::Codex => Self {
                runtime_id: kind.runtime_id().to_string(),
                display_name: "Codex CLI".to_string(),
                executable_name: "codex".to_string(),
                protocol_family: "codex-exec-jsonl-probe".to_string(),
                boundary_note: "subscription/API CLI agent runtime; not an HTTP ModelProvider"
                    .to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliInstallationStatus {
    Installed,
    NotInstalled,
    Unverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliCapabilityState {
    Observed,
    NotObserved,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliAgentCapabilities {
    pub headless_one_shot: CliCapabilityState,
    pub structured_jsonl_output: CliCapabilityState,
    pub resume_shape: CliCapabilityState,
    pub permission_or_sandbox_flags: CliCapabilityState,
}

impl Default for CliAgentCapabilities {
    fn default() -> Self {
        Self {
            headless_one_shot: CliCapabilityState::Unknown,
            structured_jsonl_output: CliCapabilityState::Unknown,
            resume_shape: CliCapabilityState::Unknown,
            permission_or_sandbox_flags: CliCapabilityState::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliAgentProbeReport {
    pub runtime_id: String,
    pub executable_name: String,
    pub status: CliInstallationStatus,
    pub resolved_path: Option<PathBuf>,
    pub version: Option<String>,
    pub capabilities: CliAgentCapabilities,
    pub probe_warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CliAgentRuntimeConfig {
    pub executable_override: Option<PathBuf>,
    pub search_paths: Option<Vec<PathBuf>>,
    pub probe_timeout: Duration,
    pub probe_output_cap: usize,
}

impl Default for CliAgentRuntimeConfig {
    fn default() -> Self {
        Self {
            executable_override: None,
            search_paths: None,
            probe_timeout: Duration::from_secs(3),
            probe_output_cap: 8 * 1024,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HeadlessProbeRequest {
    pub prompt: String,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub evidence_context: ProcessEvidenceContext,
}

impl HeadlessProbeRequest {
    pub fn new(prompt: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            prompt: prompt.into(),
            cwd: cwd.into(),
            timeout: Duration::from_secs(30),
            evidence_context: ProcessEvidenceContext::default(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_evidence_context(mut self, context: ProcessEvidenceContext) -> Self {
        self.evidence_context = context;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliAgentRunStatus {
    Completed,
    NonZeroExit,
    MalformedOutput,
    TimedOut,
    Cancelled,
}

#[derive(Debug)]
pub struct CliAgentRunOutcome {
    pub runtime_id: String,
    pub turn_id: TurnId,
    pub provider_session_id: ProviderSessionId,
    pub status: CliAgentRunStatus,
    pub argv_redacted: Vec<String>,
    pub canonical_events: Vec<godmode_types::ProviderStreamEvent>,
    pub parse_warnings: Vec<String>,
    pub unmapped_frame_count: usize,
    pub external_session_id: Option<String>,
    pub process: ProcessExecutionOutcome,
}

#[derive(Debug, Error)]
pub enum CliAgentError {
    #[error("CLI executable `{executable}` was not found")]
    ExecutableMissing { executable: String },
    #[error("invalid CLI probe input field `{field}`: {reason}")]
    InvalidInput { field: &'static str, reason: String },
    #[error(transparent)]
    Process(#[from] ProcessExecutionError),
}

#[async_trait]
pub trait CliAgentRuntimeBoundary: Send + Sync {
    fn descriptor(&self) -> &CliAgentDescriptor;

    async fn probe_installation(&self) -> Result<CliAgentProbeReport, CliAgentError>;

    async fn run_headless_probe(
        &self,
        request: HeadlessProbeRequest,
        cancellation: ProcessCancellation,
    ) -> Result<CliAgentRunOutcome, CliAgentError>;
}

pub struct SupervisedCliAgent {
    kind: CliAgentKind,
    descriptor: CliAgentDescriptor,
    executor: ProcessExecutor,
    config: CliAgentRuntimeConfig,
}

impl SupervisedCliAgent {
    pub fn claude_code(executor: ProcessExecutor) -> Self {
        Self::new(CliAgentKind::ClaudeCode, executor)
    }

    pub fn codex(executor: ProcessExecutor) -> Self {
        Self::new(CliAgentKind::Codex, executor)
    }

    pub fn new(kind: CliAgentKind, executor: ProcessExecutor) -> Self {
        Self {
            kind,
            descriptor: CliAgentDescriptor::for_kind(kind),
            executor,
            config: CliAgentRuntimeConfig::default(),
        }
    }

    pub fn with_config(mut self, config: CliAgentRuntimeConfig) -> Self {
        self.config = config;
        self
    }

    fn resolve_executable(&self) -> Result<PathBuf, CliAgentError> {
        resolve_executable(
            &self.descriptor.executable_name,
            self.config.executable_override.as_deref(),
            self.config.search_paths.as_deref(),
        )
        .ok_or_else(|| CliAgentError::ExecutableMissing {
            executable: self.descriptor.executable_name.clone(),
        })
    }

    fn headless_argv(&self, executable: &Path, prompt: &str) -> Vec<String> {
        let executable = executable.to_string_lossy().into_owned();
        match self.kind {
            CliAgentKind::ClaudeCode => vec![
                executable,
                "-p".to_string(),
                prompt.to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ],
            CliAgentKind::Codex => vec![
                executable,
                "exec".to_string(),
                "--json".to_string(),
                prompt.to_string(),
            ],
        }
    }

    fn redacted_argv_shape(&self) -> Vec<String> {
        match self.kind {
            CliAgentKind::ClaudeCode => vec![
                self.descriptor.executable_name.clone(),
                "-p".to_string(),
                "<prompt>".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ],
            CliAgentKind::Codex => vec![
                self.descriptor.executable_name.clone(),
                "exec".to_string(),
                "--json".to_string(),
                "<prompt>".to_string(),
            ],
        }
    }

    async fn run_probe_command(
        &self,
        executable: &Path,
        argument: &str,
    ) -> Result<ProcessExecutionOutcome, ProcessExecutionError> {
        let argv = vec![
            executable.to_string_lossy().into_owned(),
            argument.to_string(),
        ];
        let request =
            ProcessExecutionRequest::new(argv, std::env::temp_dir(), ProcessProfile::ReadOnly)
                .with_timeout(self.config.probe_timeout)
                .with_output_caps(self.config.probe_output_cap, self.config.probe_output_cap);
        self.executor
            .execute(
                request,
                ProcessCancellation::new(CancellationToken::new(), CancellationReason::Shutdown),
            )
            .await
    }
}

#[async_trait]
impl CliAgentRuntimeBoundary for SupervisedCliAgent {
    fn descriptor(&self) -> &CliAgentDescriptor {
        &self.descriptor
    }

    async fn probe_installation(&self) -> Result<CliAgentProbeReport, CliAgentError> {
        let executable = resolve_executable(
            &self.descriptor.executable_name,
            self.config.executable_override.as_deref(),
            self.config.search_paths.as_deref(),
        );
        let Some(executable) = executable else {
            return Ok(CliAgentProbeReport {
                runtime_id: self.descriptor.runtime_id.clone(),
                executable_name: self.descriptor.executable_name.clone(),
                status: CliInstallationStatus::NotInstalled,
                resolved_path: None,
                version: None,
                capabilities: CliAgentCapabilities::default(),
                probe_warnings: Vec::new(),
            });
        };

        let mut warnings = Vec::new();
        let version_result = self.run_probe_command(&executable, "--version").await;
        let (status, version) = match version_result {
            Ok(outcome) if outcome.succeeded() => {
                let version = outcome
                    .stdout
                    .lossy_string()
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .map(|line| line.trim().chars().take(160).collect::<String>());
                (CliInstallationStatus::Installed, version)
            }
            Ok(outcome) => {
                warnings.push(format!(
                    "--version exited unsuccessfully: completion {:?}, exit {:?}",
                    outcome.completion, outcome.exit_code
                ));
                (CliInstallationStatus::Unverified, None)
            }
            Err(error) => {
                warnings.push(format!("--version probe could not execute: {error}"));
                (CliInstallationStatus::Unverified, None)
            }
        };

        let mut capabilities = CliAgentCapabilities::default();
        match self.run_probe_command(&executable, "--help").await {
            Ok(outcome) if outcome.succeeded() => {
                capabilities = parse_capabilities(self.kind, &outcome.stdout.lossy_string());
            }
            Ok(outcome) => warnings.push(format!(
                "--help exited unsuccessfully: completion {:?}, exit {:?}",
                outcome.completion, outcome.exit_code
            )),
            Err(error) => warnings.push(format!("--help probe could not execute: {error}")),
        }

        Ok(CliAgentProbeReport {
            runtime_id: self.descriptor.runtime_id.clone(),
            executable_name: self.descriptor.executable_name.clone(),
            status,
            resolved_path: Some(executable),
            version,
            capabilities,
            probe_warnings: warnings,
        })
    }

    async fn run_headless_probe(
        &self,
        request: HeadlessProbeRequest,
        cancellation: ProcessCancellation,
    ) -> Result<CliAgentRunOutcome, CliAgentError> {
        if request.prompt.trim().is_empty() {
            return Err(CliAgentError::InvalidInput {
                field: "prompt",
                reason: "prompt must not be empty".to_string(),
            });
        }
        let executable = self.resolve_executable()?;
        let argv = self.headless_argv(&executable, &request.prompt);
        let turn_id = TurnId::new();
        let provider_session_id = ProviderSessionId::new();
        let process_request = ProcessExecutionRequest::new(
            argv,
            &request.cwd,
            ProcessProfile::Custom(self.descriptor.runtime_id.clone()),
        )
        .with_timeout(request.timeout)
        .with_evidence_context(request.evidence_context);
        let process = self.executor.execute(process_request, cancellation).await?;
        let parsed = parser::parse_structured_jsonl(
            self.kind,
            &process.stdout.lossy_string(),
            turn_id.as_ref(),
            provider_session_id.as_ref(),
        );
        let status = match process.completion {
            ProcessCompletionKind::TimedOut => CliAgentRunStatus::TimedOut,
            ProcessCompletionKind::Cancelled => CliAgentRunStatus::Cancelled,
            ProcessCompletionKind::Exited if process.exit_code != Some(0) => {
                CliAgentRunStatus::NonZeroExit
            }
            ProcessCompletionKind::Exited if !parsed.parse_warnings.is_empty() => {
                CliAgentRunStatus::MalformedOutput
            }
            ProcessCompletionKind::Exited => CliAgentRunStatus::Completed,
        };
        Ok(CliAgentRunOutcome {
            runtime_id: self.descriptor.runtime_id.clone(),
            turn_id,
            provider_session_id,
            status,
            argv_redacted: self.redacted_argv_shape(),
            canonical_events: parsed.events,
            parse_warnings: parsed.parse_warnings,
            unmapped_frame_count: parsed.unmapped_frame_count,
            external_session_id: parsed.external_session_id,
            process,
        })
    }
}

fn parse_capabilities(kind: CliAgentKind, help: &str) -> CliAgentCapabilities {
    let observed = |present: bool| {
        if present {
            CliCapabilityState::Observed
        } else {
            CliCapabilityState::NotObserved
        }
    };
    match kind {
        CliAgentKind::ClaudeCode => CliAgentCapabilities {
            headless_one_shot: observed(help.contains("-p") || help.contains("--print")),
            structured_jsonl_output: observed(
                help.contains("--output-format") && help.contains("stream-json"),
            ),
            resume_shape: observed(help.contains("--resume") || help.contains("resume")),
            permission_or_sandbox_flags: observed(help.contains("permission")),
        },
        CliAgentKind::Codex => CliAgentCapabilities {
            headless_one_shot: observed(help.contains("exec")),
            structured_jsonl_output: observed(help.contains("--json")),
            resume_shape: observed(help.contains("resume")),
            permission_or_sandbox_flags: observed(help.contains("--sandbox")),
        },
    }
}

fn resolve_executable(
    executable_name: &str,
    override_path: Option<&Path>,
    search_paths: Option<&[PathBuf]>,
) -> Option<PathBuf> {
    if let Some(path) = override_path {
        return executable_file(path).then(|| canonical_or_original(path));
    }
    let paths = search_paths
        .map(|paths| paths.to_vec())
        .or_else(|| std::env::var_os("PATH").map(|value| std::env::split_paths(&value).collect()))
        .unwrap_or_default();
    paths
        .iter()
        .map(|dir| dir.join(executable_name))
        .find_map(|path| executable_file(&path).then(|| canonical_or_original(&path)))
}

fn canonical_or_original(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn executable_file(path: &Path) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
