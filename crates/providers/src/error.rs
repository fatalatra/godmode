use godmode_types::{ErrorKind, ProviderStreamError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimeoutPhase {
    Connect,
    ResponseHead,
    StreamIdle,
    ReadBody,
    TotalRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProviderError {
    #[error("provider `{0}` is already registered")]
    DuplicateProvider(String),
    #[error("provider `{0}` is not registered")]
    MissingProvider(String),
    #[error("model `{model}` is not available from provider `{provider}`")]
    UnsupportedModel { provider: String, model: String },
    #[error("provider stream was cancelled")]
    Cancelled,
    #[error("provider transport failed: {0}")]
    Transport(String),
    #[error("provider authentication is missing{0}")]
    AuthMissingDetail(String),
    #[error("provider authentication is invalid (status {status:?}): {message}")]
    AuthInvalid {
        status: Option<u16>,
        message: String,
    },
    #[error("provider permission denied: {message}")]
    PermissionDenied { message: String },
    #[error("provider endpoint is unreachable: {message}")]
    EndpointUnreachable { message: String },
    #[error("provider endpoint is misconfigured: {message}")]
    EndpointMisconfigured { message: String },
    #[error("provider rate limited the request: {message}")]
    RateLimited {
        retry_after_ms: Option<u64>,
        message: String,
    },
    #[error("provider quota or credits are exhausted: {message}")]
    QuotaExhausted {
        retry_after_ms: Option<u64>,
        message: String,
    },
    #[error("provider is overloaded or unavailable: {message}")]
    ProviderOverloaded { retryable: bool, message: String },
    #[error("provider request timed out during {phase:?}")]
    Timeout { phase: TimeoutPhase },
    #[error("provider stream was interrupted: {message}")]
    StreamInterrupted {
        message: String,
        partial_output_preserved: bool,
    },
    #[error("provider protocol violation; expected {expected}: {detail}")]
    ProtocolViolation { expected: String, detail: String },
    #[error("provider stream is malformed: {detail}")]
    MalformedStream { detail: String },
    #[error("provider capability `{capability}` is unavailable: {message}")]
    CapabilityUnavailable { capability: String, message: String },
    #[error("provider model `{model}` is unavailable")]
    ModelUnavailable { model: String },
    #[error("secret reference `{reference}` could not be resolved")]
    SecretUnavailable { reference: String },
    #[error("provider adapter is misconfigured: {message}")]
    Misconfigured { message: String },
    #[error("provider error: {message}")]
    Unknown { message: String },
}

impl ProviderError {
    pub fn auth_missing() -> Self {
        Self::AuthMissingDetail(String::new())
    }

    pub fn stable_code(&self) -> &'static str {
        match self {
            Self::DuplicateProvider(_) => "duplicate-provider",
            Self::MissingProvider(_) => "missing-provider",
            Self::UnsupportedModel { .. } | Self::ModelUnavailable { .. } => "model-unavailable",
            Self::Cancelled => "cancelled",
            Self::Transport(_) => "transport-error",
            Self::AuthMissingDetail(_) => "auth-missing",
            Self::AuthInvalid { .. } => "auth-invalid",
            Self::PermissionDenied { .. } => "permission-denied",
            Self::EndpointUnreachable { .. } => "endpoint-unreachable",
            Self::EndpointMisconfigured { .. } => "endpoint-misconfigured",
            Self::RateLimited { .. } => "rate-limited",
            Self::QuotaExhausted { .. } => "quota-exhausted",
            Self::ProviderOverloaded { .. } => "provider-overloaded",
            Self::Timeout { .. } => "timeout",
            Self::StreamInterrupted { .. } => "stream-interrupted",
            Self::ProtocolViolation { .. } => "protocol-violation",
            Self::MalformedStream { .. } => "malformed-stream",
            Self::CapabilityUnavailable { .. } => "capability-unavailable",
            Self::SecretUnavailable { .. } => "secret-unavailable",
            Self::Misconfigured { .. } => "adapter-misconfigured",
            Self::Unknown { .. } => "unknown-provider-error",
        }
    }

    pub fn retryable(&self) -> bool {
        match self {
            Self::Transport(_) | Self::EndpointUnreachable { .. } => true,
            Self::RateLimited { .. } | Self::ProviderOverloaded { .. } => true,
            Self::Timeout { .. } | Self::StreamInterrupted { .. } => false,
            Self::Cancelled
            | Self::DuplicateProvider(_)
            | Self::MissingProvider(_)
            | Self::UnsupportedModel { .. }
            | Self::ModelUnavailable { .. }
            | Self::AuthMissingDetail(_)
            | Self::AuthInvalid { .. }
            | Self::PermissionDenied { .. }
            | Self::EndpointMisconfigured { .. }
            | Self::QuotaExhausted { .. }
            | Self::ProtocolViolation { .. }
            | Self::MalformedStream { .. }
            | Self::CapabilityUnavailable { .. }
            | Self::SecretUnavailable { .. }
            | Self::Misconfigured { .. }
            | Self::Unknown { .. } => false,
        }
    }

    pub fn retry_after_ms(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after_ms, .. }
            | Self::QuotaExhausted { retry_after_ms, .. } => *retry_after_ms,
            _ => None,
        }
    }

    pub fn error_kind(&self) -> ErrorKind {
        match self {
            Self::DuplicateProvider(_)
            | Self::MissingProvider(_)
            | Self::Misconfigured { .. }
            | Self::SecretUnavailable { .. } => ErrorKind::Internal,
            Self::AuthMissingDetail(_)
            | Self::AuthInvalid { .. }
            | Self::PermissionDenied { .. } => ErrorKind::Permission,
            _ => ErrorKind::Provider,
        }
    }

    pub fn to_stream_error(&self) -> ProviderStreamError {
        ProviderStreamError {
            code: self.stable_code().to_string(),
            kind: self.error_kind(),
            message: self.to_string(),
            retryable: self.retryable(),
            retry_after_ms: self.retry_after_ms(),
            evidence_refs: None,
            caused_by: None,
        }
    }
}
