use crate::cli::{os, GitCli};
use crate::containment::validate_revision_argument;
use crate::error::GitError;
use crate::evidence::{EvidenceTextInput, GitEvidenceStore};
use godmode_core::Redactor;
use godmode_types::{EvidenceKind, EvidenceReference};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatusEntryKind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Ignored,
    Conflicted,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_path: Option<String>,
    pub index_status: char,
    pub worktree_status: char,
    pub kind: StatusEntryKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeStatusReport {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub dirty: bool,
    pub conflicted: bool,
    pub entries: Vec<StatusEntry>,
    pub status_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiffFileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Untracked,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub status: DiffFileStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffInspectionOptions {
    pub max_status_entries: usize,
    pub inline_patch_bytes: usize,
    pub captured_patch_bytes: usize,
}

impl Default for DiffInspectionOptions {
    fn default() -> Self {
        Self {
            max_status_entries: 1024,
            inline_patch_bytes: 64 * 1024,
            captured_patch_bytes: 256 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffInspection {
    pub base_ref: String,
    pub changed_files: Vec<ChangedFile>,
    pub stat: String,
    pub stat_truncated: bool,
    pub patch_preview: String,
    pub patch_total_bytes: u64,
    pub patch_captured_bytes: u64,
    pub patch_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_evidence: Option<EvidenceReference>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInspection {
    pub status: WorktreeStatusReport,
    pub diff: DiffInspection,
}

pub(crate) fn inspect_status(
    git: &GitCli,
    path: &Path,
    max_entries: usize,
) -> Result<WorktreeStatusReport, GitError> {
    let output = git.run_checked(
        path,
        &[
            os("status"),
            os("--porcelain=v1"),
            os("--branch"),
            os("--untracked-files=all"),
            os("-z"),
        ],
        &[],
        1024 * 1024,
        "inspect git status",
    )?;
    let (branch, entries, status_truncated) =
        parse_status_porcelain_z(&output.stdout.bytes, max_entries);
    let head_output = git.run(
        path,
        &[os("rev-parse"), os("--verify"), os("HEAD")],
        &[],
        8192,
        "inspect git HEAD",
    );
    let head = head_output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| output.stdout.lossy_string().trim().to_string());
    let conflicted = entries
        .iter()
        .any(|entry| entry.kind == StatusEntryKind::Conflicted);
    let dirty = entries
        .iter()
        .any(|entry| entry.kind != StatusEntryKind::Ignored);
    Ok(WorktreeStatusReport {
        path: path.to_string_lossy().into_owned(),
        branch,
        head,
        dirty,
        conflicted,
        entries,
        status_truncated,
    })
}

pub(crate) fn inspect_diff(
    git: &GitCli,
    path: &Path,
    base_ref: &str,
    options: DiffInspectionOptions,
    evidence_store: Option<&GitEvidenceStore>,
    redactor: &Redactor,
    task_id: Option<&str>,
) -> Result<DiffInspection, GitError> {
    validate_revision_argument(base_ref)?;
    let status = inspect_status(git, path, options.max_status_entries)?;

    let name_status = git.run_checked(
        path,
        &[
            os("diff"),
            os("--name-status"),
            os("-z"),
            os("--find-renames"),
            os(base_ref),
            os("--"),
        ],
        &[],
        1024 * 1024,
        "inspect git diff names",
    )?;
    let mut changed_files = parse_diff_name_status_z(&name_status.stdout.bytes);
    let diff_paths: BTreeSet<String> = changed_files
        .iter()
        .map(|changed| changed.path.clone())
        .collect();
    for entry in status.entries.iter().filter(|entry| {
        entry.kind == StatusEntryKind::Untracked && !diff_paths.contains(&entry.path)
    }) {
        changed_files.push(ChangedFile {
            path: entry.path.clone(),
            status: DiffFileStatus::Untracked,
            original_path: None,
        });
    }

    let untracked_paths: Vec<String> = status
        .entries
        .iter()
        .filter(|entry| entry.kind == StatusEntryKind::Untracked)
        .map(|entry| entry.path.clone())
        .collect();
    let stat_output = git.run_checked(
        path,
        &[
            os("diff"),
            os("--stat"),
            os("--find-renames"),
            os(base_ref),
            os("--"),
        ],
        &[],
        options.inline_patch_bytes,
        "inspect git diff stat",
    )?;
    let stat_text = append_untracked_no_index_output(
        git,
        path,
        &untracked_paths,
        stat_output.stdout.lossy_string(),
        options.inline_patch_bytes,
        "--stat",
    )?;
    let patch_output = git.run_checked(
        path,
        &[
            os("diff"),
            os("--binary"),
            os("--find-renames"),
            os(base_ref),
            os("--"),
        ],
        &[],
        options.captured_patch_bytes,
        "inspect git patch",
    )?;
    let patch_bytes = append_untracked_patch_bytes(
        git,
        path,
        &untracked_paths,
        patch_output.stdout.bytes.clone(),
        patch_output.stdout.total_bytes,
        patch_output.stdout.truncated(),
        options.captured_patch_bytes,
    )?;

    let captured_patch = String::from_utf8_lossy(&patch_bytes.bytes).into_owned();
    let inline_limit = options.inline_patch_bytes.min(captured_patch.len());
    let mut boundary = inline_limit;
    while boundary > 0 && !captured_patch.is_char_boundary(boundary) {
        boundary -= 1;
    }
    let patch_preview = captured_patch[..boundary].to_string();
    let patch_truncated = patch_bytes.capture_truncated
        || patch_bytes.total_bytes > options.inline_patch_bytes as u64;
    let patch_evidence = evidence_store
        .map(|store| {
            store.persist_text(EvidenceTextInput {
                kind: EvidenceKind::Patch,
                title: Some("git diff patch"),
                task_id,
                media_type: "text/x-diff",
                text: &captured_patch,
                output_truncated: patch_bytes.capture_truncated,
                redactor,
            })
        })
        .transpose()?;

    Ok(DiffInspection {
        base_ref: base_ref.to_string(),
        changed_files,
        stat: stat_text.text,
        stat_truncated: stat_output.stdout.truncated() || stat_text.truncated,
        patch_preview,
        patch_total_bytes: patch_bytes.total_bytes,
        patch_captured_bytes: patch_bytes.bytes.len() as u64,
        patch_truncated,
        patch_evidence,
        conflicts: status
            .entries
            .iter()
            .filter(|entry| entry.kind == StatusEntryKind::Conflicted)
            .map(|entry| entry.path.clone())
            .collect(),
    })
}

pub(crate) fn inspect_worktree(
    git: &GitCli,
    path: &Path,
    base_ref: &str,
    options: DiffInspectionOptions,
    evidence_store: Option<&GitEvidenceStore>,
    redactor: &Redactor,
    task_id: Option<&str>,
) -> Result<WorktreeInspection, GitError> {
    let status = inspect_status(git, path, options.max_status_entries)?;
    let diff = inspect_diff(
        git,
        path,
        base_ref,
        options,
        evidence_store,
        redactor,
        task_id,
    )?;
    Ok(WorktreeInspection { status, diff })
}

struct AppendedText {
    text: String,
    truncated: bool,
}

fn append_untracked_no_index_output(
    git: &GitCli,
    path: &Path,
    untracked_paths: &[String],
    initial: String,
    cap: usize,
    mode: &str,
) -> Result<AppendedText, GitError> {
    let mut text = initial;
    let mut truncated = text.len() >= cap;
    for file in untracked_paths {
        if text.len() >= cap {
            truncated = true;
            break;
        }
        let remaining = cap.saturating_sub(text.len());
        let output = git.run(
            path,
            &[
                os("diff"),
                os("--no-index"),
                os(mode),
                os("/dev/null"),
                os("--"),
                os(file.clone()),
            ],
            &[],
            remaining,
            "inspect untracked file diff",
        )?;
        if !output.status.success() && output.status.code() != Some(1) {
            return Err(GitError::CommandFailed {
                operation: "inspect untracked file diff",
                command: output.command,
                status: output.status.to_string(),
                stderr: output.stderr.lossy_string(),
            });
        }
        truncated |= output.stdout.truncated();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&output.stdout.lossy_string());
    }
    Ok(AppendedText { text, truncated })
}

struct CombinedPatchBytes {
    bytes: Vec<u8>,
    total_bytes: u64,
    capture_truncated: bool,
}

fn append_untracked_patch_bytes(
    git: &GitCli,
    path: &Path,
    untracked_paths: &[String],
    initial_bytes: Vec<u8>,
    initial_total_bytes: u64,
    initial_truncated: bool,
    cap: usize,
) -> Result<CombinedPatchBytes, GitError> {
    let mut bytes = initial_bytes;
    let mut total_bytes = initial_total_bytes;
    let mut capture_truncated = initial_truncated;
    for file in untracked_paths {
        let remaining = cap.saturating_sub(bytes.len());
        let output = git.run(
            path,
            &[
                os("diff"),
                os("--no-index"),
                os("--binary"),
                os("/dev/null"),
                os("--"),
                os(file.clone()),
            ],
            &[],
            remaining,
            "inspect untracked file patch",
        )?;
        if !output.status.success() && output.status.code() != Some(1) {
            return Err(GitError::CommandFailed {
                operation: "inspect untracked file patch",
                command: output.command,
                status: output.status.to_string(),
                stderr: output.stderr.lossy_string(),
            });
        }
        total_bytes = total_bytes.saturating_add(output.stdout.total_bytes);
        capture_truncated |= output.stdout.truncated();
        if remaining > 0 {
            bytes.extend_from_slice(&output.stdout.bytes);
        }
    }
    Ok(CombinedPatchBytes {
        bytes,
        total_bytes,
        capture_truncated,
    })
}

fn parse_status_porcelain_z(
    bytes: &[u8],
    max_entries: usize,
) -> (Option<String>, Vec<StatusEntry>, bool) {
    let mut branch = None;
    let mut entries = Vec::new();
    let mut truncated = false;
    let records: Vec<&[u8]> = bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .collect();
    let mut index = 0;
    while index < records.len() {
        let record = records[index];
        if record.starts_with(b"## ") {
            branch = Some(String::from_utf8_lossy(&record[3..]).into_owned());
            index += 1;
            continue;
        }
        if record.len() < 4 {
            index += 1;
            continue;
        }
        let index_status = record[0] as char;
        let worktree_status = record[1] as char;
        let path = String::from_utf8_lossy(&record[3..]).into_owned();
        let mut original_path = None;
        if (matches!(index_status, 'R' | 'C') || matches!(worktree_status, 'R' | 'C'))
            && index + 1 < records.len()
        {
            original_path = Some(String::from_utf8_lossy(records[index + 1]).into_owned());
            index += 1;
        }
        let kind = status_kind(index_status, worktree_status);
        if entries.len() >= max_entries {
            truncated = true;
        } else {
            entries.push(StatusEntry {
                path,
                original_path,
                index_status,
                worktree_status,
                kind,
            });
        }
        index += 1;
    }
    (branch, entries, truncated)
}

fn status_kind(index_status: char, worktree_status: char) -> StatusEntryKind {
    let pair = [index_status, worktree_status];
    if matches!(
        pair,
        ['D', 'D'] | ['A', 'U'] | ['U', 'D'] | ['U', 'A'] | ['D', 'U'] | ['A', 'A'] | ['U', 'U']
    ) {
        return StatusEntryKind::Conflicted;
    }
    match (index_status, worktree_status) {
        ('?', '?') => StatusEntryKind::Untracked,
        ('!', '!') => StatusEntryKind::Ignored,
        ('R', _) | (_, 'R') => StatusEntryKind::Renamed,
        ('C', _) | (_, 'C') => StatusEntryKind::Copied,
        ('A', _) | (_, 'A') => StatusEntryKind::Added,
        ('D', _) | (_, 'D') => StatusEntryKind::Deleted,
        ('T', _) | (_, 'T') => StatusEntryKind::TypeChanged,
        ('M', _) | (_, 'M') => StatusEntryKind::Modified,
        _ => StatusEntryKind::Unknown,
    }
}

fn parse_diff_name_status_z(bytes: &[u8]) -> Vec<ChangedFile> {
    let fields: Vec<&[u8]> = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .collect();
    let mut changed = Vec::new();
    let mut index = 0;
    while index < fields.len() {
        let status_field = String::from_utf8_lossy(fields[index]).into_owned();
        let status_character = status_field.chars().next().unwrap_or('?');
        index += 1;
        if index >= fields.len() {
            break;
        }
        let (path, original_path) = if matches!(status_character, 'R' | 'C') {
            let original = String::from_utf8_lossy(fields[index]).into_owned();
            index += 1;
            if index >= fields.len() {
                break;
            }
            let renamed_to = String::from_utf8_lossy(fields[index]).into_owned();
            index += 1;
            (renamed_to, Some(original))
        } else {
            let path = String::from_utf8_lossy(fields[index]).into_owned();
            index += 1;
            (path, None)
        };
        changed.push(ChangedFile {
            path,
            status: match status_character {
                'A' => DiffFileStatus::Added,
                'M' => DiffFileStatus::Modified,
                'D' => DiffFileStatus::Deleted,
                'R' => DiffFileStatus::Renamed,
                'C' => DiffFileStatus::Copied,
                'T' => DiffFileStatus::TypeChanged,
                _ => DiffFileStatus::Unknown,
            },
            original_path,
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_z_status_with_rename_and_conflict() {
        let bytes =
            b"## godmode/task-test\0R  new name.txt\0old name.txt\0UU conflicted.txt\0?? new.txt\0";
        let (branch, entries, truncated) = parse_status_porcelain_z(bytes, 20);
        assert_eq!(branch.as_deref(), Some("godmode/task-test"));
        assert_eq!(entries[0].kind, StatusEntryKind::Renamed);
        assert_eq!(entries[0].original_path.as_deref(), Some("old name.txt"));
        assert_eq!(entries[1].kind, StatusEntryKind::Conflicted);
        assert_eq!(entries[2].kind, StatusEntryKind::Untracked);
        assert!(!truncated);
    }

    #[test]
    fn parses_diff_name_status() {
        let bytes = b"R100\0old.txt\0new.txt\0A\0added.txt\0M\0modified.txt\0";
        let files = parse_diff_name_status_z(bytes);
        assert_eq!(files[0].status, DiffFileStatus::Renamed);
        assert_eq!(files[0].original_path.as_deref(), Some("old.txt"));
        assert_eq!(files[1].status, DiffFileStatus::Added);
        assert_eq!(files[2].status, DiffFileStatus::Modified);
    }
}
