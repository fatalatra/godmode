use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("I/O error during {operation}: {source}")]
    Io {
        operation: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "git command failed during {operation}: `{command}` exited with {status}; stderr: {stderr}"
    )]
    CommandFailed {
        operation: &'static str,
        command: String,
        status: String,
        stderr: String,
    },
    #[error("`{path}` is not inside a non-bare Git worktree")]
    NotARepository { path: PathBuf },
    #[error("project root `{path}` cannot derive a sibling .godmode worktree root")]
    InvalidProjectRoot { path: PathBuf },
    #[error("task id `{task_id}` cannot be used as a safe path/ref component")]
    InvalidTaskId { task_id: String },
    #[error("Git revision/ref `{reference}` is empty or unsafe as a command argument")]
    InvalidReference { reference: String },
    #[error("path `{path}` escapes configured worktree root `{root}`")]
    ContainmentEscape { root: PathBuf, path: PathBuf },
    #[error("path `{path}` is a symlink; worktree provisioning does not follow symlinks")]
    SymlinkRejected { path: PathBuf },
    #[error("worktree path `{path}` already exists")]
    WorktreeAlreadyExists { path: PathBuf },
    #[error("path `{path}` exists but is not registered as a Git worktree for this repository")]
    WorktreeNotRegistered { path: PathBuf },
    #[error("existing worktree at `{path}` does not match expected branch `{expected_branch}`")]
    WorktreeBranchMismatch {
        path: PathBuf,
        expected_branch: String,
        actual_branch: Option<String>,
    },
    #[error("branch `{branch}` already exists and reuse was not requested")]
    BranchAlreadyExists { branch: String },
    #[error("worktree `{path}` is dirty; cleanup requires explicit destructive approval")]
    DirtyWorktree { path: PathBuf },
    #[error("worktree `{path}` has no committed HEAD for checkpointing")]
    UnbornHead { path: PathBuf },
    #[error("git output was malformed during {operation}: {detail}")]
    MalformedOutput {
        operation: &'static str,
        detail: String,
    },
}

impl GitError {
    pub(crate) fn io(operation: &'static str, source: std::io::Error) -> Self {
        Self::Io { operation, source }
    }
}
