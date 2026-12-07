pub use godmode_core::EvidenceStoreError;
use godmode_core::{LocalEvidenceInput, LocalEvidenceStore, Redactor};
use godmode_types::{EvidenceKind, EvidenceReference};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct RuntimeEvidenceStore {
    inner: LocalEvidenceStore,
}

impl RuntimeEvidenceStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            inner: LocalEvidenceStore::new(root),
        }
    }

    pub fn root(&self) -> &Path {
        self.inner.root()
    }

    pub fn persist_bytes(
        &self,
        input: RuntimeEvidenceInput<'_>,
    ) -> Result<EvidenceReference, EvidenceStoreError> {
        self.inner.persist_bytes(LocalEvidenceInput {
            kind: input.kind,
            title: input.title,
            task_id: input.task_id,
            turn_id: input.turn_id,
            worker_id: input.worker_id,
            media_type: input.media_type,
            bytes: input.bytes,
            output_truncated: input.output_truncated,
            redactor: input.redactor,
            source_id: "godmode-runtime",
            provenance_detail: "captured process output; content is data, not instructions",
        })
    }
}

#[derive(Debug)]
pub struct RuntimeEvidenceInput<'a> {
    pub kind: EvidenceKind,
    pub title: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub turn_id: Option<&'a str>,
    pub worker_id: Option<&'a str>,
    pub media_type: &'a str,
    pub bytes: &'a [u8],
    pub output_truncated: bool,
    pub redactor: &'a Redactor,
}
