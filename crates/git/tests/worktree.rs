use godmode_core::{ProjectId, Task, ThreadId};
use godmode_git::{
    canonical_worktree_root, plan_task_worktree, CheckpointOptions, CleanupOutcome, CleanupPolicy,
    DiffInspectionOptions, GitError, GitEvidenceStore, GitRepository, ProvisionWorktreeRequest,
    RemovalApproval, StatusEntryKind, WorktreeProvisionOutcome,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

struct RepoFixture {
    _temp: TempDir,
    root: PathBuf,
}

fn init_repo() -> RepoFixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    std::fs::create_dir_all(&root).unwrap();
    run_git(&root, &["init", "-q"]);
    run_git(&root, &["config", "user.email", "test@example.invalid"]);
    run_git(&root, &["config", "user.name", "godmode test"]);
    std::fs::write(root.join("tracked.txt"), "base\n").unwrap();
    run_git(&root, &["add", "tracked.txt"]);
    run_git(&root, &["commit", "-qm", "initial"]);
    RepoFixture { _temp: temp, root }
}

fn run_git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn task_id() -> String {
    godmode_types::TaskId::new().to_string()
}

#[test]
fn canonical_plan_uses_full_task_id_without_slug_or_short_id() {
    let temp = tempfile::tempdir().unwrap();
    let project_root = temp.path().join("project");
    std::fs::create_dir_all(&project_root).unwrap();
    let task = Task::new(ProjectId::new(), ThreadId::new(), "Add cost meter!");
    let plan = plan_task_worktree(&project_root, &task, "HEAD").unwrap();
    assert_eq!(
        canonical_worktree_root(&project_root).unwrap(),
        temp.path().join("project.godmode").join("worktrees")
    );
    assert_eq!(
        plan.worktree_path,
        temp.path()
            .join("project.godmode")
            .join("worktrees")
            .join(format!("task_{}", task.id))
    );
    assert_eq!(plan.branch_name, format!("godmode/task-{}", task.id));
    assert!(!plan.branch_name.contains("add-cost-meter"));
}

#[test]
fn provisions_reuses_lists_and_detects_dirty_state() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let id = task_id();
    let request = ProvisionWorktreeRequest::new(id.clone(), "HEAD");
    let plan = manager.plan(&id, "HEAD").unwrap();

    let provisioned = manager.provision(request.clone()).unwrap();
    assert_eq!(provisioned.outcome, WorktreeProvisionOutcome::Created);
    assert_eq!(
        provisioned.record.path,
        plan.worktree_path.canonicalize().unwrap()
    );
    assert_eq!(provisioned.record.branch, format!("godmode/task-{id}"));
    assert!(!provisioned.record.dirty);
    assert!(provisioned.record.path.join("tracked.txt").exists());

    let branch = run_git(&provisioned.record.path, &["branch", "--show-current"]);
    assert_eq!(branch.trim(), format!("godmode/task-{id}"));

    let listed = manager.list_worktrees().unwrap();
    assert!(listed
        .iter()
        .any(|worktree| worktree.path == provisioned.record.path && worktree.managed_by_godmode));

    std::fs::write(provisioned.record.path.join("tracked.txt"), "changed\n").unwrap();
    let dirty = manager.inspect_status(&provisioned.record.path).unwrap();
    assert!(dirty.dirty);
    assert!(dirty
        .entries
        .iter()
        .any(|entry| entry.path == "tracked.txt" && entry.kind == StatusEntryKind::Modified));

    let reused = manager.provision(request).unwrap();
    assert_eq!(reused.outcome, WorktreeProvisionOutcome::ReusedWorktree);
    assert!(reused.record.dirty);
}

#[test]
fn creates_checkpoint_ref_without_cleaning_worktree() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();
    std::fs::write(
        provisioned.record.path.join("tracked.txt"),
        "dirty checkpoint data\n",
    )
    .unwrap();
    std::fs::write(provisioned.record.path.join("staged.txt"), "staged\n").unwrap();
    run_git(&provisioned.record.path, &["add", "staged.txt"]);

    let checkpoint = manager
        .create_checkpoint(&provisioned.record.path, &id, CheckpointOptions::default())
        .unwrap();
    assert!(checkpoint
        .ref_name
        .starts_with(&format!("refs/godmode-checkpoints/task-{id}/")));
    run_git(
        &fixture.root,
        &["rev-parse", "--verify", &checkpoint.ref_name],
    );
    let tracked_snapshot = run_git(
        &fixture.root,
        &["show", &format!("{}:tracked.txt", checkpoint.commit_id)],
    );
    assert_eq!(tracked_snapshot, "dirty checkpoint data\n");
    let staged_snapshot = run_git(
        &fixture.root,
        &["show", &format!("{}:staged.txt", checkpoint.commit_id)],
    );
    assert_eq!(staged_snapshot, "staged\n");
    let status = manager.inspect_status(&provisioned.record.path).unwrap();
    assert!(status.dirty);
    assert_eq!(
        std::fs::read_to_string(provisioned.record.path.join("tracked.txt")).unwrap(),
        "dirty checkpoint data\n"
    );
}

#[test]
fn checkpoint_can_include_untracked_files_only_when_explicitly_requested() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();
    std::fs::write(provisioned.record.path.join("untracked.txt"), "untracked\n").unwrap();

    let tracked_only = manager
        .create_checkpoint(&provisioned.record.path, &id, CheckpointOptions::default())
        .unwrap();
    let missing = Command::new("git")
        .arg("-C")
        .arg(&fixture.root)
        .args(["show", &format!("{}:untracked.txt", tracked_only.commit_id)])
        .output()
        .unwrap();
    assert!(!missing.status.success());

    let with_untracked = manager
        .create_checkpoint(
            &provisioned.record.path,
            &id,
            CheckpointOptions {
                include_untracked: true,
            },
        )
        .unwrap();
    let snapshot = run_git(
        &fixture.root,
        &[
            "show",
            &format!("{}:untracked.txt", with_untracked.commit_id),
        ],
    );
    assert_eq!(snapshot, "untracked\n");
}

#[test]
fn diff_reports_changed_files_patch_evidence_and_untracked_files() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let evidence_root = fixture.root.parent().unwrap().join("evidence");
    let manager = repository
        .default_worktree_manager()
        .unwrap()
        .with_evidence_store(GitEvidenceStore::new(evidence_root));
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();
    std::fs::write(
        provisioned.record.path.join("tracked.txt"),
        "changed evidence\n",
    )
    .unwrap();
    std::fs::write(provisioned.record.path.join("new file.txt"), "new\n").unwrap();

    let inspection = manager
        .inspect_worktree(
            &provisioned.record.path,
            "HEAD",
            DiffInspectionOptions::default(),
        )
        .unwrap();
    assert!(inspection.status.dirty);
    assert!(inspection
        .diff
        .changed_files
        .iter()
        .any(|file| file.path == "tracked.txt"));
    assert!(inspection
        .diff
        .changed_files
        .iter()
        .any(|file| file.path == "new file.txt"));
    assert!(inspection.diff.patch_preview.contains("changed evidence"));
    assert!(inspection.diff.patch_preview.contains("+new"));
    assert!(!inspection.diff.stat.trim().is_empty());
    let evidence = inspection.diff.patch_evidence.unwrap();
    let artifact_path = evidence.locator.path.unwrap();
    let artifact = std::fs::read_to_string(artifact_path).unwrap();
    assert!(artifact.contains("changed evidence"));
    assert_eq!(evidence.kind, godmode_types::EvidenceKind::Patch);
    assert_eq!(evidence.task_id.as_deref(), Some(id.as_str()));
}

#[test]
fn diff_caps_large_patch_and_marks_evidence_truncated() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let evidence_root = fixture.root.parent().unwrap().join("evidence");
    let manager = repository
        .default_worktree_manager()
        .unwrap()
        .with_evidence_store(GitEvidenceStore::new(evidence_root));
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();
    let large = "x".repeat(8192);
    std::fs::write(provisioned.record.path.join("tracked.txt"), large).unwrap();

    let inspection = manager
        .inspect_diff(
            &provisioned.record.path,
            "HEAD",
            DiffInspectionOptions {
                max_status_entries: 100,
                inline_patch_bytes: 128,
                captured_patch_bytes: 512,
            },
        )
        .unwrap();
    assert!(inspection.patch_truncated);
    assert!(inspection.patch_preview.len() <= 128);
    assert!(inspection.patch_captured_bytes <= 512);
    let evidence = inspection.patch_evidence.unwrap();
    assert_eq!(
        evidence.redaction.unwrap().state,
        godmode_types::RedactionState::Truncated
    );
}

#[test]
fn cleanup_preserves_by_default_and_requires_explicit_removal_for_dirty_tree() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();

    assert_eq!(
        manager
            .cleanup(&provisioned.record.path, CleanupPolicy::Preserve)
            .unwrap(),
        CleanupOutcome::Preserved
    );
    assert!(provisioned.record.path.exists());

    std::fs::write(provisioned.record.path.join("tracked.txt"), "dirty\n").unwrap();
    assert!(matches!(
        manager.cleanup(&provisioned.record.path, CleanupPolicy::RemoveIfClean),
        Err(GitError::DirtyWorktree { .. })
    ));
    assert!(provisioned.record.path.exists());

    let removed = manager
        .cleanup(
            &provisioned.record.path,
            CleanupPolicy::RemoveApproved(RemovalApproval::explicit("test cleanup")),
        )
        .unwrap();
    assert!(matches!(
        removed,
        CleanupOutcome::RemovedWithApproval {
            was_dirty: true,
            ..
        }
    ));
    assert!(!provisioned.record.path.exists());
}

#[test]
#[cfg(unix)]
fn rejects_symlink_escape_in_worktree_path() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let root = repository.default_worktree_root().unwrap();
    std::fs::create_dir_all(&root).unwrap();
    let id = task_id();
    let outside = fixture.root.parent().unwrap().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(format!("task_{id}"))).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let result = manager.provision(ProvisionWorktreeRequest::new(id, "HEAD"));
    assert!(matches!(
        result,
        Err(GitError::ContainmentEscape { .. }) | Err(GitError::SymlinkRejected { .. })
    ));
    assert!(!outside.join("tracked.txt").exists());
}

#[test]
fn nested_worktree_root_is_excluded_from_parent_repository_status() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let nested_root = fixture.root.join(".godmode").join("worktrees");
    let manager = repository.worktree_manager(&nested_root).unwrap();
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id, "HEAD"))
        .unwrap();
    assert!(provisioned
        .record
        .path
        .starts_with(nested_root.canonicalize().unwrap()));

    let exclude = std::fs::read_to_string(fixture.root.join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude
            .lines()
            .filter(|line| *line == "/.godmode/worktrees/")
            .count(),
        1
    );
    let status = run_git(
        &fixture.root,
        &["status", "--porcelain", "--untracked-files=all"],
    );
    assert!(
        !status.contains(".godmode"),
        "parent repository sees nested worktree content: {status}"
    );

    let id = task_id();
    manager
        .provision(ProvisionWorktreeRequest::new(id, "HEAD"))
        .unwrap();
    let exclude = std::fs::read_to_string(fixture.root.join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude
            .lines()
            .filter(|line| *line == "/.godmode/worktrees/")
            .count(),
        1
    );
}

#[test]
fn detect_repository_rejects_plain_directory() {
    let temp = tempfile::tempdir().unwrap();
    assert!(matches!(
        GitRepository::discover(temp.path()),
        Err(GitError::NotARepository { .. })
    ));
}

#[test]
fn status_reports_conflict_entries() {
    let fixture = init_repo();
    let repository = GitRepository::discover(&fixture.root).unwrap();
    let manager = repository.default_worktree_manager().unwrap();
    let id = task_id();
    let provisioned = manager
        .provision(ProvisionWorktreeRequest::new(id.clone(), "HEAD"))
        .unwrap();

    std::fs::write(provisioned.record.path.join("tracked.txt"), "task branch\n").unwrap();
    run_git(&provisioned.record.path, &["add", "tracked.txt"]);
    run_git(&provisioned.record.path, &["commit", "-qm", "task change"]);

    std::fs::write(fixture.root.join("tracked.txt"), "main branch\n").unwrap();
    run_git(&fixture.root, &["add", "tracked.txt"]);
    run_git(&fixture.root, &["commit", "-qm", "main change"]);

    let merge = Command::new("git")
        .arg("-C")
        .arg(&provisioned.record.path)
        .args(["merge", "master"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let status = manager.inspect_status(&provisioned.record.path).unwrap();
    assert!(status.conflicted);
    assert!(status
        .entries
        .iter()
        .any(|entry| entry.path == "tracked.txt" && entry.kind == StatusEntryKind::Conflicted));
    let inspection = manager
        .inspect_worktree(
            &provisioned.record.path,
            "HEAD",
            DiffInspectionOptions::default(),
        )
        .unwrap();
    assert_eq!(inspection.diff.conflicts, vec!["tracked.txt".to_string()]);
}
