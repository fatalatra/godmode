use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexedFileKind {
    Rust,
    TypeScript,
    JavaScript,
    Markdown,
    Json,
    Toml,
    Shell,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexedFile {
    pub relative_path: PathBuf,
    pub size_bytes: u64,
    pub kind: IndexedFileKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexReport {
    pub root: PathBuf,
    pub files: Vec<IndexedFile>,
    pub skipped_large_files: u64,
    pub skipped_entries: u64,
}

#[derive(Debug, Error)]
pub enum IndexError {
    #[error("failed to walk workspace: {0}")]
    Walk(String),
    #[error("root path `{0}` does not exist")]
    MissingRoot(PathBuf),
}

pub fn scan_workspace(
    root: impl AsRef<Path>,
    max_file_bytes: u64,
) -> Result<IndexReport, IndexError> {
    let root = root.as_ref();
    if !root.exists() {
        return Err(IndexError::MissingRoot(root.to_path_buf()));
    }
    let mut report = IndexReport {
        root: root.to_path_buf(),
        ..IndexReport::default()
    };
    let walker = WalkBuilder::new(root)
        .follow_links(false)
        .git_ignore(true)
        .git_exclude(true)
        .hidden(true)
        .build();

    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                report.skipped_entries += 1;
                continue;
            }
        };
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => {
                report.skipped_entries += 1;
                continue;
            }
        };
        if metadata.len() > max_file_bytes {
            report.skipped_large_files += 1;
            continue;
        }
        let path = entry.path();
        let relative_path = path.strip_prefix(root).unwrap_or(path).to_path_buf();
        report.files.push(IndexedFile {
            kind: classify(path),
            relative_path,
            size_bytes: metadata.len(),
        });
    }
    report
        .files
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    Ok(report)
}

pub fn classify(path: &Path) -> IndexedFileKind {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("rs") => IndexedFileKind::Rust,
        Some("ts" | "tsx" | "mts" | "cts") => IndexedFileKind::TypeScript,
        Some("js" | "jsx" | "mjs" | "cjs") => IndexedFileKind::JavaScript,
        Some("md" | "mdx") => IndexedFileKind::Markdown,
        Some("json" | "jsonc") => IndexedFileKind::Json,
        Some("toml") => IndexedFileKind::Toml,
        Some("sh" | "bash" | "zsh") => IndexedFileKind::Shell,
        _ => IndexedFileKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_small_workspace_and_classifies_files() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("main.rs"), "fn main() {}").unwrap();
        fs::write(temp.path().join("app.tsx"), "export const x = 1;").unwrap();
        fs::write(temp.path().join("large.bin"), vec![0; 32]).unwrap();
        let report = scan_workspace(temp.path(), 24).unwrap();
        assert_eq!(report.files.len(), 2);
        assert_eq!(report.skipped_large_files, 1);
        assert!(report
            .files
            .iter()
            .any(|file| file.kind == IndexedFileKind::Rust));
        assert!(report
            .files
            .iter()
            .any(|file| file.kind == IndexedFileKind::TypeScript));
    }
}
