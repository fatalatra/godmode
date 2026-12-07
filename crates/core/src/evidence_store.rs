use crate::Redactor;
use chrono::Duration;
use godmode_types::{
    EvidenceId, EvidenceKind, EvidenceLocator, EvidenceReference, EvidenceRetention, Provenance,
    ProvenanceSource, Redaction, RedactionState, RetentionClass, Sensitivity,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// P0 retention is deliberately finite. Thirty days is long enough for local
/// review/audit of a task while preventing unbounded artifact accumulation in
/// the first vertical slice. A policy engine may later distinguish pinned,
/// diagnostic and user-retained evidence more precisely.
pub const DEFAULT_TASK_EVIDENCE_RETENTION_DAYS: i64 = 30;

#[derive(Debug, Error)]
pub enum EvidenceStoreError {
    #[error("evidence store I/O error during {operation}: {source}")]
    Io {
        operation: &'static str,
        #[source]
        source: std::io::Error,
    },
}

impl EvidenceStoreError {
    fn io(operation: &'static str, source: std::io::Error) -> Self {
        Self::Io { operation, source }
    }
}

/// Single local evidence persistence implementation owned by core. Git and
/// runtime adapters may supply provenance/source labels, but they must not
/// duplicate redaction, atomic-write, hashing or retention behavior.
#[derive(Debug, Clone)]
pub struct LocalEvidenceStore {
    root: PathBuf,
}

impl LocalEvidenceStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn persist_bytes(
        &self,
        input: LocalEvidenceInput<'_>,
    ) -> Result<EvidenceReference, EvidenceStoreError> {
        std::fs::create_dir_all(&self.root)
            .map_err(|source| EvidenceStoreError::io("create evidence directory", source))?;
        let redacted = input.redactor.redact_bytes(input.bytes);
        let bytes = redacted.bytes;
        let id = EvidenceId::new().to_string();
        let extension = match input.kind {
            EvidenceKind::Patch | EvidenceKind::Diff => "patch",
            EvidenceKind::Log | EvidenceKind::CheckOutput | EvidenceKind::TerminalOutput => "log",
            _ if input.media_type.starts_with("text/")
                || input.media_type == "application/json" =>
            {
                "txt"
            }
            _ => "bin",
        };
        let path = self.root.join(format!("{id}.{extension}"));
        let temporary_path = self.root.join(format!(".{id}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary_path)
            .map_err(|source| EvidenceStoreError::io("create evidence artifact", source))?;
        file.write_all(&bytes)
            .map_err(|source| EvidenceStoreError::io("write evidence artifact", source))?;
        file.sync_all()
            .map_err(|source| EvidenceStoreError::io("sync evidence artifact", source))?;
        drop(file);
        std::fs::rename(&temporary_path, &path)
            .map_err(|source| EvidenceStoreError::io("publish evidence artifact", source))?;

        let mut rules_applied = redacted.rules_applied;
        if input.output_truncated {
            rules_applied.push("output-capture-capped".to_string());
        }
        let redaction_state = if rules_applied
            .iter()
            .any(|rule| rule != "output-capture-capped")
        {
            RedactionState::Redacted
        } else if input.output_truncated {
            RedactionState::Truncated
        } else {
            RedactionState::None
        };
        let mut additional = BTreeMap::new();
        if input.output_truncated {
            additional.insert("outputTruncated".to_string(), serde_json::Value::Bool(true));
        }

        Ok(EvidenceReference {
            schema_version: EvidenceReference::VERSION,
            id: id.clone(),
            kind: input.kind,
            title: input.title.map(str::to_string),
            created_at: chrono::Utc::now(),
            task_id: input.task_id.map(str::to_string),
            turn_id: input.turn_id.map(str::to_string),
            worker_id: input.worker_id.map(str::to_string),
            locator: EvidenceLocator {
                uri: format!("artifact://godmode-evidence/{id}"),
                path: Some(path.to_string_lossy().into_owned()),
                sha256: Some(sha256_hex(&bytes)),
                size_bytes: Some(bytes.len() as u64),
                media_type: Some(input.media_type.to_string()),
            },
            provenance: Provenance {
                source: ProvenanceSource::System,
                source_id: Some(input.source_id.to_string()),
                untrusted_content: true,
                detail: Some(input.provenance_detail.to_string()),
                additional: BTreeMap::new(),
            },
            sensitivity: Sensitivity::Confidential,
            redaction: Some(Redaction {
                state: redaction_state,
                rules_applied,
            }),
            retention: Some(EvidenceRetention {
                class: Some(RetentionClass::TaskEvidence),
                expires_at: Some(
                    chrono::Utc::now() + Duration::days(DEFAULT_TASK_EVIDENCE_RETENTION_DAYS),
                ),
            }),
            additional,
        })
    }
}

#[derive(Debug)]
pub struct LocalEvidenceInput<'a> {
    pub kind: EvidenceKind,
    pub title: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub turn_id: Option<&'a str>,
    pub worker_id: Option<&'a str>,
    pub media_type: &'a str,
    pub bytes: &'a [u8],
    pub output_truncated: bool,
    pub redactor: &'a Redactor,
    pub source_id: &'a str,
    pub provenance_detail: &'a str,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}
