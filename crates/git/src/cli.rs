use crate::error::GitError;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;

#[derive(Clone, Debug)]
pub(crate) struct GitCli {
    executable: PathBuf,
}

impl GitCli {
    pub(crate) fn new() -> Self {
        Self {
            executable: PathBuf::from("git"),
        }
    }

    pub(crate) fn run(
        &self,
        cwd: &Path,
        args: &[OsString],
        envs: &[(OsString, OsString)],
        stdout_cap: usize,
        operation: &'static str,
    ) -> Result<GitCommandOutput, GitError> {
        let mut command = Command::new(&self.executable);
        command
            .arg("-C")
            .arg(cwd)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::null());

        for variable in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_COMMON_DIR",
        ] {
            command.env_remove(variable);
        }
        for (key, value) in envs {
            command.env(key, value);
        }

        let display_command = display_command(&self.executable, cwd, args);
        let mut child = command
            .spawn()
            .map_err(|source| GitError::io(operation, source))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GitError::io(operation, std::io::Error::other("missing stdout pipe")))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| GitError::io(operation, std::io::Error::other("missing stderr pipe")))?;

        let stdout_reader = thread::spawn(move || read_capped(stdout, stdout_cap));
        let stderr_reader = thread::spawn(move || read_capped(stderr, stdout_cap.max(8192)));
        let status = child
            .wait()
            .map_err(|source| GitError::io(operation, source))?;
        let stdout = join_reader(stdout_reader, operation)?;
        let stderr = join_reader(stderr_reader, operation)?;

        Ok(GitCommandOutput {
            status,
            stdout,
            stderr,
            command: display_command,
        })
    }

    pub(crate) fn run_checked(
        &self,
        cwd: &Path,
        args: &[OsString],
        envs: &[(OsString, OsString)],
        stdout_cap: usize,
        operation: &'static str,
    ) -> Result<GitCommandOutput, GitError> {
        let output = self.run(cwd, args, envs, stdout_cap, operation)?;
        if output.status.success() {
            Ok(output)
        } else {
            Err(GitError::CommandFailed {
                operation,
                command: output.command,
                status: output.status.to_string(),
                stderr: output.stderr.lossy_string(),
            })
        }
    }
}

fn join_reader(
    reader: thread::JoinHandle<std::io::Result<CappedBytes>>,
    operation: &'static str,
) -> Result<CappedBytes, GitError> {
    match reader.join() {
        Ok(result) => result.map_err(|source| GitError::io(operation, source)),
        Err(_) => Err(GitError::io(
            operation,
            std::io::Error::other("git output capture thread panicked"),
        )),
    }
}

fn read_capped(mut reader: impl Read, cap: usize) -> std::io::Result<CappedBytes> {
    let mut bytes = Vec::new();
    let mut total_bytes = 0_u64;
    let mut buffer = [0_u8; 8192];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total_bytes = total_bytes.saturating_add(count as u64);
        let remaining = cap.saturating_sub(bytes.len());
        if remaining > 0 {
            let take = remaining.min(count);
            bytes.extend_from_slice(&buffer[..take]);
        }
    }
    Ok(CappedBytes {
        bytes,
        total_bytes,
        cap,
    })
}

#[derive(Debug)]
pub(crate) struct GitCommandOutput {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: CappedBytes,
    pub(crate) stderr: CappedBytes,
    pub(crate) command: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CappedBytes {
    pub(crate) bytes: Vec<u8>,
    pub(crate) total_bytes: u64,
    pub(crate) cap: usize,
}

impl CappedBytes {
    pub(crate) fn truncated(&self) -> bool {
        self.total_bytes > self.cap as u64
    }

    pub(crate) fn lossy_string(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

fn display_command(executable: &Path, cwd: &Path, args: &[OsString]) -> String {
    let mut parts = vec![
        executable.to_string_lossy().into_owned(),
        "-C".to_string(),
        cwd.to_string_lossy().into_owned(),
    ];
    parts.extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
    parts.join(" ")
}

pub(crate) fn os(value: impl Into<String>) -> OsString {
    OsString::from(value.into())
}

pub(crate) fn os_path(path: &Path) -> OsString {
    path.as_os_str().to_os_string()
}
