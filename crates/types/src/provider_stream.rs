use crate::capability::{CapabilityId, CapabilityScope};
use crate::common::{ErrorKind, Provenance, Redaction, Sensitivity};
use crate::usage::CostStatus;
use chrono::{DateTime, Utc};
use serde::{de::Error as DeError, Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderStreamEventType {
    Lifecycle,
    MessageStart,
    MessageDelta,
    MessageEnd,
    ToolCallStart,
    ToolCallDelta,
    ToolCallEnd,
    ReasoningDelta,
    UsageUpdate,
    QuotaUpdate,
    RateLimitUpdate,
    ProviderStatus,
    PermissionRequest,
    Warning,
    Error,
    Cancelled,
    Completed,
}

impl ProviderStreamEventType {
    pub fn is_terminal_truth(self) -> bool {
        matches!(self, Self::Completed | Self::Error | Self::Cancelled)
    }

    pub fn is_nonterminal_diagnostic_or_control(self) -> bool {
        matches!(
            self,
            Self::Lifecycle | Self::PermissionRequest | Self::QuotaUpdate
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamLifecycleState {
    Started,
    Heartbeat,
    Interrupted,
    Resumed,
    WaitingInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamMessageRole {
    Assistant,
    User,
    System,
    Tool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamChannel {
    Assistant,
    User,
    System,
    Tool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamFinishReason {
    Stop,
    Length,
    ToolUse,
    ContentFilter,
    Unknown,
}

pub type MessageFinishReason = StreamFinishReason;
pub type CompletedFinishReason = StreamFinishReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReasoningVisibility {
    Visible,
    SummaryOnly,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamUsageSource {
    ProviderReported,
    RuntimeReported,
    Estimated,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamUsageScope {
    Turn,
    Session,
    AccountWindow,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamTokenUsage {
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub cached_input: Option<u64>,
    #[serde(default)]
    pub cache_write: Option<u64>,
    #[serde(default)]
    pub reasoning_output: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamActionUsage {
    #[serde(default)]
    pub requests: Option<u64>,
    #[serde(default)]
    pub tool_calls: Option<u64>,
    #[serde(default)]
    pub agent_steps: Option<u64>,
    #[serde(default)]
    pub vm_seconds: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamCostUnit {
    Usd,
    OpenrouterCredit,
    DevinAcu,
    PlanCredit,
    Request,
    UnknownUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamCostBasis {
    ProviderReturnedExactCost,
    ProviderTokensPlusPricebookEstimate,
    ClientSideEquivalentEstimate,
    SubscriptionOrPlanIncluded,
    LocalNoVendorCharge,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamCost {
    pub cost_micro_usd: Option<u64>,
    pub cost_status: CostStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<StreamCostUnit>,
    pub basis: StreamCostBasis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamUsage {
    pub source: StreamUsageSource,
    pub scope: StreamUsageScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<StreamTokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<StreamActionUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<StreamCost>,
}

impl StreamUsage {
    pub fn has_measurement(&self) -> bool {
        self.tokens.is_some() || self.actions.is_some() || self.cost.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StreamQuotaUnit {
    Token,
    Request,
    PlanCredit,
    OpenrouterCredit,
    DevinAcu,
    UnknownUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuotaStatus {
    Available,
    Depleted,
    Limited,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StreamQuota {
    pub unit: StreamQuotaUnit,
    pub status: QuotaStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RateLimitStatus {
    Limited,
    Cleared,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderHealthStatus {
    Healthy,
    Degraded,
    Offline,
    Unauthorized,
    RateLimited,
    Unknown,
}

pub type ProviderCancellationReason = crate::cancellation::CancellationReason;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CancellationFinalState {
    Cancelled,
}

macro_rules! closed_payload_struct {
    ($name:ident { $($field:tt)* }) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $($field)*
        }
    };
}

closed_payload_struct!(LifecyclePayload {
    pub state: StreamLifecycleState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
});

closed_payload_struct!(MessageStartPayload {
    pub role: StreamMessageRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
});

closed_payload_struct!(MessageDeltaPayload {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<StreamChannel>,
});

closed_payload_struct!(MessageEndPayload {
    pub finish_reason: MessageFinishReason,
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolCallDisplay {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

closed_payload_struct!(ToolCallStartPayload {
    pub tool_call_id: String,
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<ToolCallDisplay>,
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "deltaKind", rename_all = "lowercase")]
pub enum ToolCallDeltaPayload {
    #[serde(rename_all = "camelCase")]
    Arguments {
        tool_call_id: String,
        arguments_delta: String,
    },
    #[serde(rename_all = "camelCase")]
    Result {
        tool_call_id: String,
        result_delta: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum ToolCallEndPayload {
    #[serde(rename_all = "camelCase")]
    Ready {
        tool_call_id: String,
        arguments: Value,
    },
    #[serde(rename_all = "camelCase")]
    Result {
        tool_call_id: String,
        output: Value,
        is_error: bool,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        tool_call_id: String,
        error: ProviderStreamError,
        is_error: bool,
    },
    #[serde(rename_all = "camelCase")]
    Cancelled {
        tool_call_id: String,
        partial_output_preserved: bool,
    },
}

closed_payload_struct!(ReasoningDeltaPayload {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<ReasoningVisibility>,
});

closed_payload_struct!(UsageUpdatePayload {
    pub usage: StreamUsage,
});

closed_payload_struct!(QuotaUpdatePayload {
    pub quota: StreamQuota,
});

closed_payload_struct!(RateLimitUpdatePayload {
    pub status: RateLimitStatus,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
});

closed_payload_struct!(ProviderStatusPayload {
    pub status: ProviderHealthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation: Option<Vec<String>>,
});

closed_payload_struct!(PermissionRequestPayload {
    pub request_id: String,
    /// Provider/runtime-supplied display label only; it is untrusted and never authority.
    pub operation: String,
    /// Display-only untrusted prompt text. Approval decisions must bind to capabilityId/scopeSummary.
    pub approval_prompt: String,
    pub capability_id: CapabilityId,
    pub scope_summary: CapabilityScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
});

closed_payload_struct!(WarningPayload {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderStreamError {
    pub code: String,
    pub kind: ErrorKind,
    pub message: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_refs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caused_by: Option<Vec<String>>,
}

closed_payload_struct!(ErrorPayload {
    pub error: ProviderStreamError,
});

closed_payload_struct!(CancelledPayload {
    pub reason: ProviderCancellationReason,
    pub final_state: CancellationFinalState,
    pub partial_output_preserved: bool,
});

closed_payload_struct!(CompletedPayload {
    pub finish_reason: CompletedFinishReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<StreamUsage>,
});

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ProviderStreamPayload {
    Lifecycle(LifecyclePayload),
    MessageStart(MessageStartPayload),
    MessageDelta(MessageDeltaPayload),
    MessageEnd(MessageEndPayload),
    ToolCallStart(ToolCallStartPayload),
    ToolCallDelta(ToolCallDeltaPayload),
    ToolCallEnd(ToolCallEndPayload),
    ReasoningDelta(ReasoningDeltaPayload),
    UsageUpdate(UsageUpdatePayload),
    QuotaUpdate(QuotaUpdatePayload),
    RateLimitUpdate(RateLimitUpdatePayload),
    ProviderStatus(ProviderStatusPayload),
    PermissionRequest(Box<PermissionRequestPayload>),
    Warning(WarningPayload),
    Error(ErrorPayload),
    Cancelled(CancelledPayload),
    Completed(CompletedPayload),
}

impl ProviderStreamPayload {
    pub fn event_type(&self) -> ProviderStreamEventType {
        match self {
            Self::Lifecycle(_) => ProviderStreamEventType::Lifecycle,
            Self::MessageStart(_) => ProviderStreamEventType::MessageStart,
            Self::MessageDelta(_) => ProviderStreamEventType::MessageDelta,
            Self::MessageEnd(_) => ProviderStreamEventType::MessageEnd,
            Self::ToolCallStart(_) => ProviderStreamEventType::ToolCallStart,
            Self::ToolCallDelta(_) => ProviderStreamEventType::ToolCallDelta,
            Self::ToolCallEnd(_) => ProviderStreamEventType::ToolCallEnd,
            Self::ReasoningDelta(_) => ProviderStreamEventType::ReasoningDelta,
            Self::UsageUpdate(_) => ProviderStreamEventType::UsageUpdate,
            Self::QuotaUpdate(_) => ProviderStreamEventType::QuotaUpdate,
            Self::RateLimitUpdate(_) => ProviderStreamEventType::RateLimitUpdate,
            Self::ProviderStatus(_) => ProviderStreamEventType::ProviderStatus,
            Self::PermissionRequest(_) => ProviderStreamEventType::PermissionRequest,
            Self::Warning(_) => ProviderStreamEventType::Warning,
            Self::Error(_) => ProviderStreamEventType::Error,
            Self::Cancelled(_) => ProviderStreamEventType::Cancelled,
            Self::Completed(_) => ProviderStreamEventType::Completed,
        }
    }
}

/// Normalized provider stream event. `sequence` is monotonic within one turn/stream
/// attempt, starting at zero. It is not the store's writer-global domain-event
/// sequence; adapters may emit transient stream events before durable persistence.
/// Terminal truth is exactly `completed`, `error` or `cancelled`; lifecycle,
/// permission and quota events are nonterminal diagnostics/control signals.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStreamEvent {
    pub event_version: u8,
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: ProviderStreamEventType,
    pub turn_id: String,
    pub provider_session_id: String,
    pub sequence: u64,
    pub occurred_at: DateTime<Utc>,
    pub payload: ProviderStreamPayload,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_extension: Option<BTreeMap<String, Value>>,
    pub sensitivity: Sensitivity,
    pub provenance: Provenance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redaction: Option<Redaction>,
}

impl ProviderStreamEvent {
    pub const VERSION: u8 = 1;

    pub fn validate_type_payload_alignment(&self) -> Result<(), ProviderStreamContractError> {
        if self.event_type != self.payload.event_type() {
            return Err(ProviderStreamContractError::PayloadTypeMismatch {
                declared: self.event_type,
                actual: self.payload.event_type(),
            });
        }
        if !self.provenance.additional.is_empty() {
            return Err(ProviderStreamContractError::UnexpectedProvenanceExtension);
        }
        match &self.payload {
            ProviderStreamPayload::UsageUpdate(payload) if !payload.usage.has_measurement() => {
                Err(ProviderStreamContractError::MissingUsageMeasurement)
            }
            ProviderStreamPayload::Completed(payload)
                if payload
                    .usage
                    .as_ref()
                    .is_some_and(|usage| !usage.has_measurement()) =>
            {
                Err(ProviderStreamContractError::MissingUsageMeasurement)
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProviderStreamContractError {
    #[error("provider stream type {declared:?} does not match payload type {actual:?}")]
    PayloadTypeMismatch {
        declared: ProviderStreamEventType,
        actual: ProviderStreamEventType,
    },
    #[error("stream usage must carry at least one token, action or cost measurement")]
    MissingUsageMeasurement,
    #[error("provider stream provenance must not contain extension fields")]
    UnexpectedProvenanceExtension,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProviderStreamEventHelper {
    event_version: u8,
    id: String,
    #[serde(rename = "type")]
    event_type: ProviderStreamEventType,
    turn_id: String,
    provider_session_id: String,
    sequence: u64,
    occurred_at: DateTime<Utc>,
    payload: Value,
    #[serde(default)]
    provider_extension: Option<BTreeMap<String, Value>>,
    sensitivity: Sensitivity,
    provenance: Provenance,
    #[serde(default)]
    redaction: Option<Redaction>,
}

impl<'de> Deserialize<'de> for ProviderStreamEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let helper = ProviderStreamEventHelper::deserialize(deserializer)?;
        let payload = match helper.event_type {
            ProviderStreamEventType::Lifecycle => {
                serde_json::from_value::<LifecyclePayload>(helper.payload)
                    .map(ProviderStreamPayload::Lifecycle)
            }
            ProviderStreamEventType::MessageStart => {
                serde_json::from_value::<MessageStartPayload>(helper.payload)
                    .map(ProviderStreamPayload::MessageStart)
            }
            ProviderStreamEventType::MessageDelta => {
                serde_json::from_value::<MessageDeltaPayload>(helper.payload)
                    .map(ProviderStreamPayload::MessageDelta)
            }
            ProviderStreamEventType::MessageEnd => {
                serde_json::from_value::<MessageEndPayload>(helper.payload)
                    .map(ProviderStreamPayload::MessageEnd)
            }
            ProviderStreamEventType::ToolCallStart => {
                serde_json::from_value::<ToolCallStartPayload>(helper.payload)
                    .map(ProviderStreamPayload::ToolCallStart)
            }
            ProviderStreamEventType::ToolCallDelta => {
                serde_json::from_value::<ToolCallDeltaPayload>(helper.payload)
                    .map(ProviderStreamPayload::ToolCallDelta)
            }
            ProviderStreamEventType::ToolCallEnd => {
                serde_json::from_value::<ToolCallEndPayload>(helper.payload)
                    .map(ProviderStreamPayload::ToolCallEnd)
            }
            ProviderStreamEventType::ReasoningDelta => {
                serde_json::from_value::<ReasoningDeltaPayload>(helper.payload)
                    .map(ProviderStreamPayload::ReasoningDelta)
            }
            ProviderStreamEventType::UsageUpdate => {
                serde_json::from_value::<UsageUpdatePayload>(helper.payload)
                    .map(ProviderStreamPayload::UsageUpdate)
            }
            ProviderStreamEventType::QuotaUpdate => {
                serde_json::from_value::<QuotaUpdatePayload>(helper.payload)
                    .map(ProviderStreamPayload::QuotaUpdate)
            }
            ProviderStreamEventType::RateLimitUpdate => {
                serde_json::from_value::<RateLimitUpdatePayload>(helper.payload)
                    .map(ProviderStreamPayload::RateLimitUpdate)
            }
            ProviderStreamEventType::ProviderStatus => {
                serde_json::from_value::<ProviderStatusPayload>(helper.payload)
                    .map(ProviderStreamPayload::ProviderStatus)
            }
            ProviderStreamEventType::PermissionRequest => {
                serde_json::from_value::<PermissionRequestPayload>(helper.payload)
                    .map(Box::new)
                    .map(ProviderStreamPayload::PermissionRequest)
            }
            ProviderStreamEventType::Warning => {
                serde_json::from_value::<WarningPayload>(helper.payload)
                    .map(ProviderStreamPayload::Warning)
            }
            ProviderStreamEventType::Error => {
                serde_json::from_value::<ErrorPayload>(helper.payload)
                    .map(ProviderStreamPayload::Error)
            }
            ProviderStreamEventType::Cancelled => {
                serde_json::from_value::<CancelledPayload>(helper.payload)
                    .map(ProviderStreamPayload::Cancelled)
            }
            ProviderStreamEventType::Completed => {
                serde_json::from_value::<CompletedPayload>(helper.payload)
                    .map(ProviderStreamPayload::Completed)
            }
        }
        .map_err(D::Error::custom)?;
        Ok(Self {
            event_version: helper.event_version,
            id: helper.id,
            event_type: helper.event_type,
            turn_id: helper.turn_id,
            provider_session_id: helper.provider_session_id,
            sequence: helper.sequence,
            occurred_at: helper.occurred_at,
            payload,
            provider_extension: helper.provider_extension,
            sensitivity: helper.sensitivity,
            provenance: helper.provenance,
            redaction: helper.redaction,
        })
    }
}
