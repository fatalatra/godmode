use crate::error::GitError;
use std::path::{Component, Path, PathBuf};

pub fn ensure_contained_path(root: &Path, candidate: &Path) -> Result<PathBuf, GitError> {
    let resolved_root = resolve_for_containment(root)
        .map_err(|source| GitError::io("canonicalize worktree root", source))?;
    let resolved_candidate = resolve_for_containment(candidate)
        .map_err(|source| GitError::io("canonicalize contained path", source))?;
    if resolved_candidate == resolved_root || !resolved_candidate.starts_with(&resolved_root) {
        return Err(GitError::ContainmentEscape {
            root: resolved_root,
            path: resolved_candidate,
        });
    }
    Ok(resolved_candidate)
}

pub(crate) fn absolute_normal(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    Ok(normalize_lexical(&absolute))
}

fn resolve_for_containment(path: &Path) -> std::io::Result<PathBuf> {
    let absolute = absolute_normal(path)?;
    if absolute.exists() {
        return std::fs::canonicalize(&absolute).map(|path| normalize_lexical(&path));
    }

    let mut missing = Vec::new();
    let mut cursor = absolute.clone();
    loop {
        if cursor.exists() {
            break;
        }
        let Some(name) = cursor.file_name().map(|name| name.to_os_string()) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no existing ancestor for {}", absolute.display()),
            ));
        };
        missing.push(name);
        if !cursor.pop() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no existing ancestor for {}", absolute.display()),
            ));
        }
    }

    let mut resolved = std::fs::canonicalize(&cursor)?;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    Ok(normalize_lexical(&resolved))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

pub(crate) fn validate_task_id_component(task_id: &str) -> Result<(), GitError> {
    let valid = !task_id.is_empty()
        && task_id.len() <= 128
        && task_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        });
    if valid {
        Ok(())
    } else {
        Err(GitError::InvalidTaskId {
            task_id: task_id.to_string(),
        })
    }
}

pub(crate) fn validate_revision_argument(reference: &str) -> Result<(), GitError> {
    let valid = !reference.is_empty()
        && !reference.starts_with('-')
        && !reference.chars().any(char::is_control);
    if valid {
        Ok(())
    } else {
        Err(GitError::InvalidReference {
            reference: reference.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_parent_traversal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let escaped = root.join("..").join("outside");
        assert!(matches!(
            ensure_contained_path(&root, &escaped),
            Err(GitError::ContainmentEscape { .. })
        ));
    }

    #[test]
    #[cfg(unix)]
    fn rejects_symlink_escape() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(matches!(
            ensure_contained_path(&root, &link.join("child")),
            Err(GitError::ContainmentEscape { .. })
        ));
    }
}
