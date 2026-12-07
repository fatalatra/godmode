use crate::cli::{os, os_path, GitCli};
use crate::containment::{
    absolute_normal, ensure_contained_path, validate_revision_argument, validate_task_id_component,
};
use crate::error::GitError;
use crate::evidence::GitEvidenceStore;
use crate::inspect::{
    inspect_diff, inspect_status, inspect_worktree, DiffInspection, DiffInspectionOptions,
    WorktreeInspection, WorktreeStatusReport,
};
use godmode_core::{Redactor, Task};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct GitRepository {
    root: PathBuf,
    git: GitCli,
}

impl GitRepository {
    pub fn discover(path: impl AsRef<Path>) -> Result<Self, GitError> {
        let path = path.as_ref();
        let git = GitCli::new();
        let inside = git.run(
            path,
            &[os("rev-parse"), os("--is-inside-work-tree")],
            &[],
            8192,
            "detect git repository",
        )?;
        if !inside.status.success() || inside.stdout.lossy_string().trim() != "true" {
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
            });
        }
        let bare = git.run_checked(
            path,
            &[os("rev-parse"), os("--is-bare-repository")],
            &[],
            8192,
            "inspect git bare state",
        )?;
        if bare.stdout.lossy_string().trim() == "true" {
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
            });
        }
        let top_level = git.run_checked(
            path,
            &[os("rev-parse"), os("--show-toplevel")],
            &[],
            8192,
            "locate git repository root",
        )?;
        let root_text = top_level.stdout.lossy_string().trim().to_string();
        let root = std::fs::canonicalize(PathBuf::from(root_text))
            .map_err(|source| GitError::io("canonicalize git repository root", source))?;
        Ok(Self { root, git })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn default_worktree_root(&self) -> Result<PathBuf, GitError> {
        canonical_worktree_root(&self.root)
    }

    pub fn worktree_manager(
        &self,
        worktree_root: impl Into<PathBuf>,
    ) -> Result<WorktreeManager, GitError> {
        WorktreeManager::new(self.clone(), worktree_root)
    }

    pub fn default_worktree_manager(&self) -> Result<WorktreeManager, GitError> {
        let root = self.default_worktree_root()?;
        self.worktree_manager(root)
    }
}

#[derive(Clone)]
pub struct WorktreeManager {
    repository: GitRepository,
    worktree_root: PathBuf,
    evidence_store: Option<GitEvidenceStore>,
    redactor: Redactor,
}

impl WorktreeManager {
    pub fn new(
        repository: GitRepository,
        worktree_root: impl Into<PathBuf>,
    ) -> Result<Self, GitError> {
        let worktree_root = absolute_normal(&worktree_root.into())
            .map_err(|source| GitError::io("resolve configured worktree root", source))?;
        ensure_contained_path(&worktree_root, &worktree_root.join("probe"))?;
        Ok(Self {
            repository,
            worktree_root,
            evidence_store: None,
            redactor: Redactor::new(),
        })
    }

    pub fn repository(&self) -> &GitRepository {
        &self.repository
    }

    pub fn worktree_root(&self) -> &Path {
        &self.worktree_root
    }

    pub fn with_evidence_store(mut self, store: GitEvidenceStore) -> Self {
        self.evidence_store = Some(store);
        self
    }

    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    pub fn plan(
        &self,
        task_id: &str,
        base_ref: impl Into<String>,
    ) -> Result<WorktreePlan, GitError> {
        validate_task_id_component(task_id)?;
        let base_ref = base_ref.into();
        validate_revision_argument(&base_ref)?;
        Ok(WorktreePlan {
            task_id: task_id.to_string(),
            branch_name: canonical_branch_name(task_id)?,
            worktree_path: self
                .worktree_root
                .join(canonical_worktree_directory_name(task_id)?),
            base_ref,
        })
    }

    pub fn provision(
        &self,
        request: ProvisionWorktreeRequest,
    ) -> Result<ProvisionedWorktree, GitError> {
        let plan = self.plan(&request.task_id, &request.base_ref)?;
        validate_revision_argument(&request.base_ref)?;
        let root = self.prepare_root()?;
        let contained_path = ensure_contained_path(&root, &plan.worktree_path)?;
        reject_symlink(&contained_path)?;

        if contained_path.exists() {
            if !request.reuse_existing {
                return Err(GitError::WorktreeAlreadyExists {
                    path: contained_path,
                });
            }
            return self.reuse_existing_worktree(&plan, &contained_path);
        }

        let base_revision = self.resolve_revision(&request.base_ref)?;
        let branch_exists = self.branch_exists(&plan.branch_name)?;
        let mut args = vec![os("worktree"), os("add")];
        if branch_exists {
            if !request.reuse_existing {
                return Err(GitError::BranchAlreadyExists {
                    branch: plan.branch_name.clone(),
                });
            }
        } else {
            args.push(os("-b"));
            args.push(os(plan.branch_name.clone()));
        }
        args.push(os_path(&contained_path));
        if branch_exists {
            args.push(os(plan.branch_name.clone()));
        } else {
            args.push(os(request.base_ref.clone()));
        }

        self.repository.git.run_checked(
            self.repository.root(),
            &args,
            &[],
            64 * 1024,
            "provision git worktree",
        )?;
        let path = std::fs::canonicalize(&contained_path)
            .map_err(|source| GitError::io("canonicalize provisioned worktree", source))?;
        ensure_contained_path(&root, &path)?;
        let status = inspect_status(
            &self.repository.git,
            &path,
            DiffInspectionOptions::default().max_status_entries,
        )?;
        Ok(ProvisionedWorktree {
            outcome: if branch_exists {
                WorktreeProvisionOutcome::ReusedBranch
            } else {
                WorktreeProvisionOutcome::Created
            },
            record: WorktreeRecord {
                task_id: request.task_id,
                path,
                branch: plan.branch_name,
                base_revision,
                head: status.head,
                dirty: status.dirty,
            },
        })
    }

    pub fn list_worktrees(&self) -> Result<Vec<WorktreeInfo>, GitError> {
        let output = self.repository.git.run_checked(
            self.repository.root(),
            &[os("worktree"), os("list"), os("--porcelain")],
            &[],
            1024 * 1024,
            "list git worktrees",
        )?;
        let root = resolve_root_if_present(&self.worktree_root);
        Ok(parse_worktree_list_porcelain(
            &output.stdout.lossy_string(),
            root.as_deref(),
        ))
    }

    pub fn inspect_status(&self, path: impl AsRef<Path>) -> Result<WorktreeStatusReport, GitError> {
        let path = self.contained_existing_path(path.as_ref())?;
        inspect_status(
            &self.repository.git,
            &path,
            DiffInspectionOptions::default().max_status_entries,
        )
    }

    pub fn inspect_diff(
        &self,
        path: impl AsRef<Path>,
        base_ref: &str,
        options: DiffInspectionOptions,
    ) -> Result<DiffInspection, GitError> {
        let path = self.contained_existing_path(path.as_ref())?;
        let task_id = infer_task_id_from_worktree_path(&path);
        inspect_diff(
            &self.repository.git,
            &path,
            base_ref,
            options,
            self.evidence_store.as_ref(),
            &self.redactor,
            task_id.as_deref(),
        )
    }

    pub fn inspect_worktree(
        &self,
        path: impl AsRef<Path>,
        base_ref: &str,
        options: DiffInspectionOptions,
    ) -> Result<WorktreeInspection, GitError> {
        let path = self.contained_existing_path(path.as_ref())?;
        let task_id = infer_task_id_from_worktree_path(&path);
        inspect_worktree(
            &self.repository.git,
            &path,
            base_ref,
            options,
            self.evidence_store.as_ref(),
            &self.redactor,
            task_id.as_deref(),
        )
    }

    pub fn create_checkpoint(
        &self,
        path: impl AsRef<Path>,
        task_id: &str,
        options: CheckpointOptions,
    ) -> Result<Checkpoint, GitError> {
        validate_task_id_component(task_id)?;
        let path = self.contained_existing_path(path.as_ref())?;
        let head = self
            .repository
            .git
            .run(
                &path,
                &[os("rev-parse"), os("--verify"), os("HEAD")],
                &[],
                8192,
                "resolve checkpoint HEAD",
            )
            .map_err(|error| match error {
                GitError::CommandFailed { .. } => GitError::UnbornHead { path: path.clone() },
                other => other,
            })?;
        if !head.status.success() {
            return Err(GitError::UnbornHead { path: path.clone() });
        }
        let head = head.stdout.lossy_string().trim().to_string();
        let git_dir_output = self.repository.git.run_checked(
            &path,
            &[os("rev-parse"), os("--absolute-git-dir")],
            &[],
            8192,
            "locate worktree git directory",
        )?;
        let git_dir = PathBuf::from(git_dir_output.stdout.lossy_string().trim().to_string());
        let temp_dir = tempfile::tempdir()
            .map_err(|source| GitError::io("create checkpoint temporary index", source))?;
        let index_path = temp_dir.path().join("index");
        let source_index = git_dir.join("index");
        let mut envs = vec![(
            OsString::from("GIT_INDEX_FILE"),
            index_path.as_os_str().to_os_string(),
        )];
        if source_index.exists() {
            std::fs::copy(&source_index, &index_path)
                .map_err(|source| GitError::io("copy checkpoint index", source))?;
        } else {
            self.repository.git.run_checked(
                &path,
                &[os("read-tree"), os(head.clone())],
                &envs,
                8192,
                "initialize checkpoint index",
            )?;
        }

        let add_mode = if options.include_untracked {
            "-A"
        } else {
            "-u"
        };
        self.repository.git.run_checked(
            &path,
            &[os("add"), os(add_mode), os("--"), os(".")],
            &envs,
            64 * 1024,
            "stage checkpoint snapshot",
        )?;
        let tree = self
            .repository
            .git
            .run_checked(
                &path,
                &[os("write-tree")],
                &envs,
                8192,
                "write checkpoint tree",
            )?
            .stdout
            .lossy_string()
            .trim()
            .to_string();
        envs.extend([
            (OsString::from("GIT_AUTHOR_NAME"), OsString::from("godmode")),
            (
                OsString::from("GIT_AUTHOR_EMAIL"),
                OsString::from("godmode@localhost.invalid"),
            ),
            (
                OsString::from("GIT_COMMITTER_NAME"),
                OsString::from("godmode"),
            ),
            (
                OsString::from("GIT_COMMITTER_EMAIL"),
                OsString::from("godmode@localhost.invalid"),
            ),
        ]);
        let message = format!("godmode checkpoint for task {task_id}");
        let commit = self
            .repository
            .git
            .run_checked(
                &path,
                &[
                    os("commit-tree"),
                    os(tree),
                    os("-p"),
                    os(head),
                    os("-m"),
                    os(message),
                ],
                &envs,
                8192,
                "create checkpoint commit",
            )?
            .stdout
            .lossy_string()
            .trim()
            .to_string();
        let ref_name = format!("refs/godmode-checkpoints/task-{task_id}/{commit}");
        self.repository.git.run_checked(
            self.repository.root(),
            &[os("update-ref"), os(ref_name.clone()), os(commit.clone())],
            &[],
            8192,
            "record checkpoint ref",
        )?;
        Ok(Checkpoint {
            commit_id: commit,
            ref_name,
            include_untracked: options.include_untracked,
        })
    }

    pub fn cleanup(
        &self,
        path: impl AsRef<Path>,
        policy: CleanupPolicy,
    ) -> Result<CleanupOutcome, GitError> {
        let path = self.contained_existing_path(path.as_ref())?;
        match policy {
            CleanupPolicy::Preserve => Ok(CleanupOutcome::Preserved),
            CleanupPolicy::RemoveIfClean => {
                let status = self.inspect_status(&path)?;
                if status.dirty {
                    return Err(GitError::DirtyWorktree { path });
                }
                self.repository.git.run_checked(
                    self.repository.root(),
                    &[os("worktree"), os("remove"), os_path(&path)],
                    &[],
                    64 * 1024,
                    "remove clean git worktree",
                )?;
                Ok(CleanupOutcome::RemovedClean)
            }
            CleanupPolicy::RemoveApproved(approval) => {
                let status = self.inspect_status(&path)?;
                let mut args = vec![os("worktree"), os("remove")];
                if status.dirty {
                    args.push(os("--force"));
                }
                args.push(os_path(&path));
                self.repository.git.run_checked(
                    self.repository.root(),
                    &args,
                    &[],
                    64 * 1024,
                    "remove explicitly approved git worktree",
                )?;
                Ok(CleanupOutcome::RemovedWithApproval {
                    reason: approval.reason,
                    was_dirty: status.dirty,
                })
            }
        }
    }

    fn reuse_existing_worktree(
        &self,
        plan: &WorktreePlan,
        path: &Path,
    ) -> Result<ProvisionedWorktree, GitError> {
        let canonical_path = std::fs::canonicalize(path)
            .map_err(|source| GitError::io("canonicalize reusable worktree", source))?;
        let worktrees = self.list_worktrees()?;
        let Some(info) = worktrees
            .iter()
            .find(|info| same_path(&info.path, &canonical_path))
        else {
            return Err(GitError::WorktreeNotRegistered {
                path: canonical_path,
            });
        };
        let actual_branch = info.branch.clone();
        if actual_branch.as_deref() != Some(plan.branch_name.as_str()) {
            return Err(GitError::WorktreeBranchMismatch {
                path: canonical_path,
                expected_branch: plan.branch_name.clone(),
                actual_branch,
            });
        }
        let base_revision = self.resolve_revision(&plan.base_ref)?;
        let status = inspect_status(
            &self.repository.git,
            &canonical_path,
            DiffInspectionOptions::default().max_status_entries,
        )?;
        Ok(ProvisionedWorktree {
            outcome: WorktreeProvisionOutcome::ReusedWorktree,
            record: WorktreeRecord {
                task_id: plan.task_id.clone(),
                path: canonical_path,
                branch: plan.branch_name.clone(),
                base_revision,
                head: status.head,
                dirty: status.dirty,
            },
        })
    }

    fn prepare_root(&self) -> Result<PathBuf, GitError> {
        std::fs::create_dir_all(&self.worktree_root)
            .map_err(|source| GitError::io("create configured worktree root", source))?;
        let canonical = std::fs::canonicalize(&self.worktree_root)
            .map_err(|source| GitError::io("canonicalize configured worktree root", source))?;
        self.ensure_nested_root_excluded(&canonical)?;
        Ok(canonical)
    }

    fn ensure_nested_root_excluded(&self, canonical_root: &Path) -> Result<(), GitError> {
        let Ok(relative) = canonical_root.strip_prefix(self.repository.root()) else {
            return Ok(());
        };
        if relative.as_os_str().is_empty() {
            return Err(GitError::InvalidProjectRoot {
                path: canonical_root.to_path_buf(),
            });
        }
        let pattern = git_exclude_directory_pattern(relative);
        let common_dir = self.git_common_dir()?;
        let info_dir = common_dir.join("info");
        std::fs::create_dir_all(&info_dir)
            .map_err(|source| GitError::io("create git exclude metadata directory", source))?;
        let exclude_path = info_dir.join("exclude");
        let existing = match std::fs::read_to_string(&exclude_path) {
            Ok(contents) => contents,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(source) => return Err(GitError::io("read git exclude file", source)),
        };
        if existing.lines().any(|line| line == pattern) {
            return Ok(());
        }
        let mut updated = existing;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&pattern);
        updated.push('\n');
        std::fs::write(&exclude_path, updated)
            .map_err(|source| GitError::io("update git exclude file", source))
    }

    fn git_common_dir(&self) -> Result<PathBuf, GitError> {
        let output = self.repository.git.run_checked(
            self.repository.root(),
            &[os("rev-parse"), os("--git-common-dir")],
            &[],
            8192,
            "locate git common metadata directory",
        )?;
        let raw = output.stdout.lossy_string().trim().to_string();
        let path = PathBuf::from(raw);
        let path = if path.is_absolute() {
            path
        } else {
            self.repository.root().join(path)
        };
        Ok(std::fs::canonicalize(&path).unwrap_or(path))
    }

    fn contained_existing_path(&self, path: &Path) -> Result<PathBuf, GitError> {
        reject_symlink(path)?;
        ensure_contained_path(&self.worktree_root, path)
    }

    fn resolve_revision(&self, reference: &str) -> Result<String, GitError> {
        validate_revision_argument(reference)?;
        let revision = format!("{reference}^{{commit}}");
        let output = self.repository.git.run_checked(
            self.repository.root(),
            &[os("rev-parse"), os("--verify"), os(revision)],
            &[],
            8192,
            "resolve git base revision",
        )?;
        Ok(output.stdout.lossy_string().trim().to_string())
    }

    fn branch_exists(&self, branch: &str) -> Result<bool, GitError> {
        let reference = format!("refs/heads/{branch}");
        let output = self.repository.git.run(
            self.repository.root(),
            &[os("show-ref"), os("--verify"), os("--quiet"), os(reference)],
            &[],
            8192,
            "inspect task branch existence",
        )?;
        Ok(output.status.success())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreePlan {
    pub task_id: String,
    pub branch_name: String,
    pub worktree_path: PathBuf,
    pub base_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvisionWorktreeRequest {
    pub task_id: String,
    pub base_ref: String,
    pub reuse_existing: bool,
}

impl ProvisionWorktreeRequest {
    pub fn new(task_id: impl Into<String>, base_ref: impl Into<String>) -> Self {
        Self {
            task_id: task_id.into(),
            base_ref: base_ref.into(),
            reuse_existing: true,
        }
    }

    pub fn without_reuse(mut self) -> Self {
        self.reuse_existing = false;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorktreeProvisionOutcome {
    Created,
    ReusedWorktree,
    ReusedBranch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvisionedWorktree {
    pub outcome: WorktreeProvisionOutcome,
    pub record: WorktreeRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRecord {
    pub task_id: String,
    pub path: PathBuf,
    pub branch: String,
    pub base_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub dirty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
    pub managed_by_godmode: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CheckpointOptions {
    pub include_untracked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub commit_id: String,
    pub ref_name: String,
    pub include_untracked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CleanupPolicy {
    #[default]
    Preserve,
    RemoveIfClean,
    RemoveApproved(RemovalApproval),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalApproval {
    reason: String,
}

impl RemovalApproval {
    pub fn explicit(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CleanupOutcome {
    Preserved,
    RemovedClean,
    RemovedWithApproval { reason: String, was_dirty: bool },
}

pub fn canonical_branch_name(task_id: &str) -> Result<String, GitError> {
    validate_task_id_component(task_id)?;
    Ok(format!("godmode/task-{task_id}"))
}

pub fn canonical_worktree_directory_name(task_id: &str) -> Result<String, GitError> {
    validate_task_id_component(task_id)?;
    Ok(format!("task_{task_id}"))
}

pub fn canonical_worktree_root(project_root: &Path) -> Result<PathBuf, GitError> {
    let project_root = absolute_normal(project_root)
        .map_err(|source| GitError::io("resolve project root", source))?;
    let Some(name) = project_root.file_name() else {
        return Err(GitError::InvalidProjectRoot { path: project_root });
    };
    let parent = project_root.parent().unwrap_or_else(|| Path::new("/"));
    Ok(parent
        .join(format!("{}.godmode", name.to_string_lossy()))
        .join("worktrees"))
}

pub fn plan_task_worktree(
    project_root: &Path,
    task: &Task,
    base_ref: impl Into<String>,
) -> Result<WorktreePlan, GitError> {
    let root = canonical_worktree_root(project_root)?;
    validate_task_id_component(task.id.as_str())?;
    let base_ref = base_ref.into();
    validate_revision_argument(&base_ref)?;
    Ok(WorktreePlan {
        task_id: task.id.to_string(),
        branch_name: canonical_branch_name(task.id.as_str())?,
        worktree_path: root.join(canonical_worktree_directory_name(task.id.as_str())?),
        base_ref,
    })
}

fn infer_task_id_from_worktree_path(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("task_"))
        .filter(|task_id| validate_task_id_component(task_id).is_ok())
        .map(str::to_string)
}

fn reject_symlink(path: &Path) -> Result<(), GitError> {
    if let Ok(metadata) = std::fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() {
            return Err(GitError::SymlinkRejected {
                path: path.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn resolve_root_if_present(root: &Path) -> Option<PathBuf> {
    if root.exists() {
        std::fs::canonicalize(root).ok()
    } else {
        absolute_normal(root).ok()
    }
}

fn git_exclude_directory_pattern(relative: &Path) -> String {
    let mut pattern = String::from("/");
    for component in relative.components() {
        let component = component.as_os_str().to_string_lossy();
        for character in component.chars() {
            if matches!(character, '\\' | '*' | '?' | '[' | ']') {
                pattern.push('\\');
            }
            pattern.push(character);
        }
        pattern.push('/');
    }
    pattern
}

fn same_path(left: &Path, right: &Path) -> bool {
    let canonical_left = std::fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let canonical_right = std::fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    canonical_left == canonical_right
}

fn parse_worktree_list_porcelain(output: &str, managed_root: Option<&Path>) -> Vec<WorktreeInfo> {
    let mut worktrees = Vec::new();
    for block in output
        .split("\n\n")
        .filter(|block| !block.trim().is_empty())
    {
        let mut path = None;
        let mut head = None;
        let mut branch = None;
        let mut detached = false;
        let mut bare = false;
        let mut locked = false;
        let mut prunable = false;
        for line in block.lines() {
            if let Some(value) = line.strip_prefix("worktree ") {
                path = Some(PathBuf::from(value));
            } else if let Some(value) = line.strip_prefix("HEAD ") {
                head = Some(value.to_string());
            } else if let Some(value) = line.strip_prefix("branch ") {
                branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_string(),
                );
            } else if line == "detached" {
                detached = true;
            } else if line == "bare" {
                bare = true;
            } else if line.starts_with("locked") {
                locked = true;
            } else if line.starts_with("prunable") {
                prunable = true;
            }
        }
        if let Some(path) = path {
            let managed_by_godmode = managed_root
                .map(|root| {
                    let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                    canonical.starts_with(root)
                })
                .unwrap_or(false);
            worktrees.push(WorktreeInfo {
                path,
                head,
                branch,
                detached,
                bare,
                locked,
                prunable,
                managed_by_godmode,
            });
        }
    }
    worktrees
}
