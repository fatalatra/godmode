use crate::evidence::{RuntimeEvidenceInput, RuntimeEvidenceStore};
use crate::EvidenceStoreError;
use godmode_core::Redactor;
use godmode_types::{CancellationReason, EvidenceKind, EvidenceReference};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProcessProfile {
    ReadOnly,
    Build,
    Test,
    PackageManager,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEvidenceContext {
    pub stdout_kind: EvidenceKind,
    pub stderr_kind: EvidenceKind,
    pub task_id: Option<String>,
    pub turn_id: Option<String>,
    pub worker_id: Option<String>,
    pub title_prefix: Option<String>,
}

impl Default for ProcessEvidenceContext {
    fn default() -> Self {
        Self {
            stdout_kind: EvidenceKind::TerminalOutput,
            stderr_kind: EvidenceKind::Diagnostic,
            task_id: None,
            turn_id: None,
            worker_id: None,
            title_prefix: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessExecutionRequest {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub profile: ProcessProfile,
    pub timeout: Duration,
    pub termination_grace: Duration,
    pub stdout_cap: usize,
    pub stderr_cap: usize,
    pub evidence_context: ProcessEvidenceContext,
}

impl ProcessExecutionRequest {
    pub fn new(
        argv: impl IntoIterator<Item = impl Into<String>>,
        cwd: impl Into<PathBuf>,
        profile: ProcessProfile,
    ) -> Self {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            cwd: cwd.into(),
            env: BTreeMap::new(),
            profile,
            timeout: Duration::from_secs(120),
            termination_grace: Duration::from_millis(500),
            stdout_cap: 64 * 1024,
            stderr_cap: 64 * 1024,
            evidence_context: ProcessEvidenceContext::default(),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_output_caps(mut self, stdout_cap: usize, stderr_cap: usize) -> Self {
        self.stdout_cap = stdout_cap;
        self.stderr_cap = stderr_cap;
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_evidence_context(mut self, context: ProcessEvidenceContext) -> Self {
        self.evidence_context = context;
        self
    }

    fn validate(&self) -> Result<(), ProcessExecutionError> {
        if self.argv.is_empty() || self.argv[0].is_empty() {
            return Err(ProcessExecutionError::InvalidInput {
                field: "argv",
                reason: "argv must contain a non-empty executable at index 0".to_string(),
            });
        }
        if self.argv.iter().any(|argument| argument.contains('\0')) {
            return Err(ProcessExecutionError::InvalidInput {
                field: "argv",
                reason: "arguments must not contain NUL bytes".to_string(),
            });
        }
        if self.env.iter().any(|(key, value)| {
            key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0')
        }) {
            return Err(ProcessExecutionError::InvalidInput {
                field: "env",
                reason: "environment keys must be non-empty and neither keys nor values may contain NUL or '=' in keys".to_string(),
            });
        }
        if self.timeout.is_zero() {
            return Err(ProcessExecutionError::InvalidInput {
                field: "timeout",
                reason: "timeout must be greater than zero".to_string(),
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ProcessCancellation {
    token: CancellationToken,
    reason: CancellationReason,
}

impl ProcessCancellation {
    pub fn new(token: CancellationToken, reason: CancellationReason) -> Self {
        Self { token, reason }
    }

    pub fn user_cancel(token: CancellationToken) -> Self {
        Self::new(token, CancellationReason::UserCancel)
    }

    pub fn token(&self) -> &CancellationToken {
        &self.token
    }

    pub fn reason(&self) -> CancellationReason {
        self.reason
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProcessCompletionKind {
    Exited,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProcessCleanupMode {
    UnixProcessGroup,
    ChildProcessOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedOutput {
    pub bytes: Vec<u8>,
    pub total_bytes: u64,
    pub captured_bytes: u64,
    pub truncated: bool,
    pub capture_interrupted: bool,
    pub redaction_rules_applied: Vec<String>,
}

impl CappedOutput {
    pub fn lossy_string(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct ProcessExecutionOutcome {
    pub profile: ProcessProfile,
    pub argv_digest: String,
    pub env_keys: Vec<String>,
    pub cwd: PathBuf,
    pub completion: ProcessCompletionKind,
    pub termination_reason: Option<CancellationReason>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub duration_ms: u64,
    pub stdout: CappedOutput,
    pub stderr: CappedOutput,
    pub stdout_evidence: Option<EvidenceReference>,
    pub stderr_evidence: Option<EvidenceReference>,
    pub cleanup_mode: ProcessCleanupMode,
    pub termination_warnings: Vec<String>,
}

impl ProcessExecutionOutcome {
    pub fn succeeded(&self) -> bool {
        self.completion == ProcessCompletionKind::Exited && self.exit_code == Some(0)
    }
}

#[derive(Debug, Error)]
pub enum ProcessExecutionError {
    #[error("invalid process input field `{field}`: {reason}")]
    InvalidInput { field: &'static str, reason: String },
    #[error("failed to spawn `{program}`: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("process I/O error during {operation}: {source}")]
    Io {
        operation: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("failed to capture {stream} output: {reason}")]
    OutputCapture {
        stream: &'static str,
        reason: String,
    },
    #[error(transparent)]
    Evidence(#[from] EvidenceStoreError),
}

impl ProcessExecutionError {
    fn io(operation: &'static str, source: io::Error) -> Self {
        Self::Io { operation, source }
    }
}

#[derive(Clone)]
pub struct ProcessExecutor {
    evidence_store: Option<RuntimeEvidenceStore>,
    redactor: Redactor,
}

impl Default for ProcessExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessExecutor {
    pub fn new() -> Self {
        Self {
            evidence_store: None,
            redactor: Redactor::new(),
        }
    }

    pub fn with_evidence_store(mut self, store: RuntimeEvidenceStore) -> Self {
        self.evidence_store = Some(store);
        self
    }

    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    pub(crate) fn evidence_capture_enabled(&self) -> bool {
        self.evidence_store.is_some()
    }

    pub async fn execute(
        &self,
        request: ProcessExecutionRequest,
        cancellation: ProcessCancellation,
    ) -> Result<ProcessExecutionOutcome, ProcessExecutionError> {
        request.validate()?;
        let started = Instant::now();
        let cwd = std::fs::canonicalize(&request.cwd)
            .map_err(|source| ProcessExecutionError::io("canonicalize process cwd", source))?;
        let argv_digest = digest_argv(&request.argv);
        let env_keys = request.env.keys().cloned().collect();
        let program = request.argv[0].clone();
        let mut command = Command::new(&program);
        command
            .args(&request.argv[1..])
            .current_dir(&cwd)
            .env_clear()
            .envs(filtered_host_environment())
            .envs(&request.env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            command.process_group(0);
        }
        let mut child = command
            .spawn()
            .map_err(|source| ProcessExecutionError::Spawn {
                program: program.clone(),
                source,
            })?;
        let pid = child.id();
        let stdout = child.stdout.take().ok_or_else(|| {
            ProcessExecutionError::io(
                "open process stdout",
                io::Error::other("missing stdout pipe"),
            )
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            ProcessExecutionError::io(
                "open process stderr",
                io::Error::other("missing stderr pipe"),
            )
        })?;
        let stdout_task = spawn_capture(stdout, request.stdout_cap);
        let stderr_task = spawn_capture(stderr, request.stderr_cap);

        enum WaitEvent {
            Exited(io::Result<std::process::ExitStatus>),
            TimedOut,
            Cancelled,
        }

        let event = {
            let wait = child.wait();
            tokio::pin!(wait);
            let timeout = tokio::time::sleep(request.timeout);
            tokio::pin!(timeout);
            tokio::select! {
                status = &mut wait => WaitEvent::Exited(status),
                () = &mut timeout => WaitEvent::TimedOut,
                () = cancellation.token().cancelled() => WaitEvent::Cancelled,
            }
        };

        let mut termination_warnings = Vec::new();
        let (completion, exit_status) = match event {
            WaitEvent::Exited(status) => (
                ProcessCompletionKind::Exited,
                Some(
                    status
                        .map_err(|source| ProcessExecutionError::io("wait for process", source))?,
                ),
            ),
            WaitEvent::TimedOut => {
                let status = terminate_child(
                    &mut child,
                    pid,
                    request.termination_grace,
                    &mut termination_warnings,
                )
                .await?;
                (ProcessCompletionKind::TimedOut, status)
            }
            WaitEvent::Cancelled => {
                let status = terminate_child(
                    &mut child,
                    pid,
                    request.termination_grace,
                    &mut termination_warnings,
                )
                .await?;
                (ProcessCompletionKind::Cancelled, status)
            }
        };

        let raw_stdout = finish_capture(stdout_task, "stdout").await?;
        let raw_stderr = finish_capture(stderr_task, "stderr").await?;
        let stdout_evidence = self
            .persist_stream_evidence(
                &request,
                "stdout",
                request.evidence_context.stdout_kind,
                &raw_stdout,
            )
            .await?;
        let stderr_evidence = self
            .persist_stream_evidence(
                &request,
                "stderr",
                request.evidence_context.stderr_kind,
                &raw_stderr,
            )
            .await?;
        let stdout = scrub_output(raw_stdout, &self.redactor);
        let stderr = scrub_output(raw_stderr, &self.redactor);
        let (exit_code, signal) = exit_status
            .map(exit_code_and_signal)
            .unwrap_or((None, None));
        let termination_reason = match completion {
            ProcessCompletionKind::Exited => None,
            ProcessCompletionKind::TimedOut => Some(CancellationReason::Timeout),
            ProcessCompletionKind::Cancelled => Some(cancellation.reason()),
        };

        Ok(ProcessExecutionOutcome {
            profile: request.profile,
            argv_digest,
            env_keys,
            cwd,
            completion,
            termination_reason,
            exit_code,
            signal,
            duration_ms: started.elapsed().as_millis() as u64,
            stdout,
            stderr,
            stdout_evidence,
            stderr_evidence,
            cleanup_mode: cleanup_mode(),
            termination_warnings,
        })
    }

    async fn persist_stream_evidence(
        &self,
        request: &ProcessExecutionRequest,
        stream: &str,
        kind: EvidenceKind,
        output: &RawCapturedOutput,
    ) -> Result<Option<EvidenceReference>, ProcessExecutionError> {
        let Some(store) = &self.evidence_store else {
            return Ok(None);
        };
        let title = request
            .evidence_context
            .title_prefix
            .as_deref()
            .map(|prefix| format!("{prefix} {stream}"))
            .unwrap_or_else(|| format!("process {stream}"));
        store
            .persist_bytes(RuntimeEvidenceInput {
                kind,
                title: Some(&title),
                task_id: request.evidence_context.task_id.as_deref(),
                turn_id: request.evidence_context.turn_id.as_deref(),
                worker_id: request.evidence_context.worker_id.as_deref(),
                media_type: "text/plain",
                bytes: &output.bytes,
                output_truncated: output.truncated,
                redactor: &self.redactor,
            })
            .map(Some)
            .map_err(ProcessExecutionError::from)
    }
}

#[derive(Debug, Clone, Default)]
struct RawCapturedOutput {
    bytes: Vec<u8>,
    total_bytes: u64,
    captured_bytes: u64,
    truncated: bool,
    capture_interrupted: bool,
}

struct CaptureHandle {
    state: std::sync::Arc<std::sync::Mutex<RawCapturedOutput>>,
    task: JoinHandle<io::Result<()>>,
}

fn spawn_capture(
    mut reader: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    cap: usize,
) -> CaptureHandle {
    let state = std::sync::Arc::new(std::sync::Mutex::new(RawCapturedOutput::default()));
    let task_state = state.clone();
    let task = tokio::spawn(async move {
        let mut buffer = [0_u8; 8192];
        loop {
            let count = reader.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            let mut snapshot = task_state
                .lock()
                .map_err(|_| io::Error::other("process output capture state lock poisoned"))?;
            snapshot.total_bytes = snapshot.total_bytes.saturating_add(count as u64);
            let remaining = cap.saturating_sub(snapshot.bytes.len());
            if remaining > 0 {
                let take = remaining.min(count);
                snapshot.bytes.extend_from_slice(&buffer[..take]);
                snapshot.captured_bytes = snapshot.bytes.len() as u64;
            }
            snapshot.truncated = snapshot.total_bytes > cap as u64;
        }
        Ok(())
    });
    CaptureHandle { state, task }
}

async fn finish_capture(
    handle: CaptureHandle,
    stream: &'static str,
) -> Result<RawCapturedOutput, ProcessExecutionError> {
    let CaptureHandle { state, mut task } = handle;
    match tokio::time::timeout(Duration::from_secs(1), &mut task).await {
        Ok(Ok(Ok(()))) => snapshot_capture_state(&state, false)
            .map_err(|reason| ProcessExecutionError::OutputCapture { stream, reason }),
        Ok(Ok(Err(source))) => Err(ProcessExecutionError::io("read process output", source)),
        Ok(Err(error)) => Err(ProcessExecutionError::OutputCapture {
            stream,
            reason: format!("capture task failed: {error}"),
        }),
        Err(_) => {
            task.abort();
            snapshot_capture_state(&state, true)
                .map_err(|reason| ProcessExecutionError::OutputCapture { stream, reason })
        }
    }
}

fn snapshot_capture_state(
    state: &std::sync::Mutex<RawCapturedOutput>,
    interrupted: bool,
) -> Result<RawCapturedOutput, String> {
    let mut snapshot = state
        .lock()
        .map_err(|_| "process output capture state lock poisoned".to_string())?
        .clone();
    snapshot.capture_interrupted |= interrupted;
    snapshot.truncated |= interrupted;
    Ok(snapshot)
}

fn scrub_output(raw: RawCapturedOutput, redactor: &Redactor) -> CappedOutput {
    let redacted = redactor.redact_bytes(&raw.bytes);
    CappedOutput {
        bytes: redacted.bytes,
        total_bytes: raw.total_bytes,
        captured_bytes: raw.captured_bytes,
        truncated: raw.truncated,
        capture_interrupted: raw.capture_interrupted,
        redaction_rules_applied: redacted.rules_applied,
    }
}

fn digest_argv(argv: &[String]) -> String {
    let mut hasher = Sha256::new();
    for argument in argv {
        hasher.update((argument.len() as u64).to_be_bytes());
        hasher.update(argument.as_bytes());
    }
    let digest = hasher.finalize();
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

fn filtered_host_environment() -> BTreeMap<std::ffi::OsString, std::ffi::OsString> {
    #[cfg(unix)]
    const ALLOWED: &[&str] = &[
        "PATH",
        "HOME",
        "TMPDIR",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TZ",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
    ];
    #[cfg(windows)]
    const ALLOWED: &[&str] = &[
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "TEMP",
        "TMP",
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "COMSPEC",
    ];
    #[cfg(not(any(unix, windows)))]
    const ALLOWED: &[&str] = &["PATH", "HOME", "TMPDIR"];

    let mut environment = BTreeMap::new();
    for key in ALLOWED {
        if let Some(value) = std::env::var_os(key) {
            environment.insert(std::ffi::OsString::from(key), value);
        }
    }
    environment
}

fn cleanup_mode() -> ProcessCleanupMode {
    #[cfg(unix)]
    {
        ProcessCleanupMode::UnixProcessGroup
    }
    #[cfg(not(unix))]
    {
        ProcessCleanupMode::ChildProcessOnly
    }
}

async fn terminate_child(
    child: &mut Child,
    pid: Option<u32>,
    grace: Duration,
    warnings: &mut Vec<String>,
) -> Result<Option<std::process::ExitStatus>, ProcessExecutionError> {
    signal_termination(pid, false, warnings);
    let wait_after_term = {
        let wait = child.wait();
        tokio::pin!(wait);
        let grace_timer = tokio::time::sleep(grace);
        tokio::pin!(grace_timer);
        tokio::select! {
            status = &mut wait => Some(status.map_err(|source| ProcessExecutionError::io("wait for terminated process", source))?),
            () = &mut grace_timer => None,
        }
    };
    if wait_after_term.is_some() {
        kill_remaining_process_group_after_leader_exit(pid, warnings);
        return Ok(wait_after_term);
    }

    signal_termination(pid, true, warnings);
    if let Err(error) = child.start_kill() {
        warnings.push(format!("direct child kill failed: {error}"));
    }
    let status = child
        .wait()
        .await
        .map_err(|source| ProcessExecutionError::io("wait for killed process", source))?;
    Ok(Some(status))
}

#[cfg(unix)]
fn signal_termination(pid: Option<u32>, force: bool, warnings: &mut Vec<String>) {
    let Some(pid) = pid else {
        warnings.push("process id unavailable before process-group termination".to_string());
        return;
    };
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    let result = unsafe { libc::kill(-(pid as i32), signal) };
    if result != 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            warnings.push(format!(
                "process-group {} failed: {}",
                if force { "SIGKILL" } else { "SIGTERM" },
                error
            ));
        }
    }
}

#[cfg(not(unix))]
fn signal_termination(_pid: Option<u32>, force: bool, warnings: &mut Vec<String>) {
    if !force {
        warnings.push(
            "process-group cooperative termination is not implemented on this platform; direct child kill will be used"
                .to_string(),
        );
    }
}

#[cfg(unix)]
fn kill_remaining_process_group_after_leader_exit(pid: Option<u32>, warnings: &mut Vec<String>) {
    let Some(pid) = pid else {
        return;
    };
    let exists = unsafe { libc::kill(-(pid as i32), 0) } == 0;
    if exists {
        signal_termination(Some(pid), true, warnings);
    }
}

#[cfg(not(unix))]
fn kill_remaining_process_group_after_leader_exit(_pid: Option<u32>, _warnings: &mut Vec<String>) {}

fn exit_code_and_signal(status: std::process::ExitStatus) -> (Option<i32>, Option<i32>) {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        (status.code(), status.signal())
    }
    #[cfg(not(unix))]
    {
        (status.code(), None)
    }
}
