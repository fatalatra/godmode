mod cli;
mod containment;
mod error;
mod evidence;
mod inspect;
mod worktree;

pub use containment::ensure_contained_path;
pub use error::GitError;
pub use evidence::{EvidenceTextInput, GitEvidenceStore};
pub use inspect::{
    ChangedFile, DiffFileStatus, DiffInspection, DiffInspectionOptions, StatusEntry,
    StatusEntryKind, WorktreeInspection, WorktreeStatusReport,
};
pub use worktree::{
    canonical_branch_name, canonical_worktree_directory_name, canonical_worktree_root,
    plan_task_worktree, Checkpoint, CheckpointOptions, CleanupOutcome, CleanupPolicy,
    GitRepository, ProvisionWorktreeRequest, ProvisionedWorktree, RemovalApproval, WorktreeInfo,
    WorktreeManager, WorktreePlan, WorktreeProvisionOutcome, WorktreeRecord,
};
