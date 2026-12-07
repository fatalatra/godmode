use godmode_core::InvalidTaskTransition;
use godmode_types::usage::UsageCostContractError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    AuditHash(#[from] godmode_core::AuditHashError),
    #[error(transparent)]
    UsageCostContract(#[from] UsageCostContractError),
    #[error(transparent)]
    DomainEventContract(#[from] godmode_types::events::DomainEventContractError),
    #[error("invalid stored timestamp `{0}`")]
    InvalidTimestamp(i64),
    #[error("invalid stored enum value `{value}` for {column}")]
    InvalidEnum { column: &'static str, value: String },
    #[error("invalid task transition: {0}")]
    InvalidTaskTransition(#[from] InvalidTaskTransition),
    #[error("invalid {entity} transition from {from} via {command}")]
    InvalidTransition {
        entity: &'static str,
        from: String,
        command: String,
    },
    #[error("{entity} `{id}` was not found")]
    NotFound { entity: &'static str, id: String },
    #[error("{entity} `{id}` already exists")]
    AlreadyExists { entity: &'static str, id: String },
    #[error("idempotency key `{key}` is already bound to a different usage record")]
    IdempotencyConflict { key: String },
    #[error("provider account secret reference `{0}` is invalid; only non-secret secret://godmode/ references may be stored")]
    InvalidSecretReference(String),
    #[error("database schema version {found} is newer than supported version {supported}")]
    FutureSchemaVersion { found: u64, supported: u64 },
    #[error("store lock was poisoned")]
    PoisonedLock,
    #[error("sequenced events cannot be inserted again")]
    EventAlreadySequenced,
    #[error("audit events with a hash chain or sequence cannot be inserted again")]
    AuditAlreadyLinked,
}

pub type StoreResult<T> = Result<T, StoreError>;
