use crate::error::ProviderError;
use godmode_core::CancellationHandle;
use godmode_types::{
    CancellationFinalState, CancelledPayload, CompletedFinishReason, CompletedPayload, EventId,
    LifecyclePayload, MessageDeltaPayload, MessageStartPayload, Provenance, ProvenanceSource,
    ProviderStreamEvent, ProviderStreamPayload, RateLimitStatus, RateLimitUpdatePayload, Redaction,
    Sensitivity, StreamChannel, StreamCost, StreamCostBasis, StreamCostUnit, StreamLifecycleState,
    StreamMessageRole, StreamTokenUsage, StreamUsage, StreamUsageScope, StreamUsageSource,
    UsageUpdatePayload, WarningPayload, LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION,
};
use godmode_types::{CancellationReason, CostStatus};
use serde_json::Value;
use std::collections::BTreeMap;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedEmission {
    pub(crate) payload: ProviderStreamPayload,
    pub(crate) sensitivity: Sensitivity,
}

impl ParsedEmission {
    pub(crate) fn new(payload: ProviderStreamPayload, sensitivity: Sensitivity) -> Self {
        Self {
            payload,
            sensitivity,
        }
    }
}

pub(crate) async fn emit_cancellation(
    emitter: &mut NormalizedStreamEmitter,
    cancel: &CancellationHandle,
    partial_output_preserved: bool,
) -> bool {
    cancel.begin_cancelling();
    let reason = cancel.reason().unwrap_or(CancellationReason::Unknown);
    let sent = emitter.cancelled(reason, partial_output_preserved).await;
    cancel.mark_cancelled();
    sent
}

pub(crate) struct NormalizedStreamEmitter {
    tx: mpsc::Sender<Result<ProviderStreamEvent, ProviderError>>,
    turn_id: String,
    provider_session_id: String,
    provider_id: String,
    protocol: &'static str,
    sequence: u64,
    terminal_sent: bool,
}

impl NormalizedStreamEmitter {
    pub(crate) fn new(
        tx: mpsc::Sender<Result<ProviderStreamEvent, ProviderError>>,
        turn_id: impl Into<String>,
        provider_session_id: impl Into<String>,
        provider_id: impl Into<String>,
        protocol: &'static str,
    ) -> Self {
        Self {
            tx,
            turn_id: turn_id.into(),
            provider_session_id: provider_session_id.into(),
            provider_id: provider_id.into(),
            protocol,
            // Sequence is scoped to one stream attempt. Retry/resume attempts must
            // construct a fresh emitter so numbering resets, and must mark the new
            // boundary with lifecycle started/resumed before emitting attempt events.
            sequence: 0,
            terminal_sent: false,
        }
    }

    pub(crate) async fn emit(
        &mut self,
        payload: ProviderStreamPayload,
        sensitivity: Sensitivity,
    ) -> bool {
        let event_type = payload.event_type();
        if self.terminal_sent {
            return true;
        }
        if event_type.is_terminal_truth() {
            self.terminal_sent = true;
        }
        // providerExtension is unredacted passthrough space. Only static non-secret
        // adapter labels are written here; never copy provider-controlled payloads,
        // authorization material, API keys, or credential-bearing request data.
        let mut provider_extension = BTreeMap::new();
        provider_extension.insert(
            "provider".to_string(),
            Value::String(self.provider_id.clone()),
        );
        provider_extension.insert(
            "protocol".to_string(),
            Value::String(self.protocol.to_string()),
        );
        let event = ProviderStreamEvent {
            event_version: ProviderStreamEvent::VERSION,
            id: EventId::new().to_string(),
            event_type,
            turn_id: self.turn_id.clone(),
            provider_session_id: self.provider_session_id.clone(),
            sequence: self.sequence,
            occurred_at: chrono::Utc::now(),
            payload,
            provider_extension: Some(provider_extension),
            sensitivity,
            provenance: Provenance {
                source: ProvenanceSource::Provider,
                source_id: Some(self.provider_id.clone()),
                untrusted_content: true,
                detail: None,
                additional: BTreeMap::new(),
            },
            redaction: Some(Redaction::default()),
        };
        self.sequence += 1;
        self.tx.send(Ok(event)).await.is_ok()
    }

    pub(crate) async fn lifecycle_started(&mut self, detail: Option<String>) -> bool {
        self.emit(
            ProviderStreamPayload::Lifecycle(LifecyclePayload {
                state: StreamLifecycleState::Started,
                detail,
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn lifecycle_interrupted(&mut self, detail: impl Into<String>) -> bool {
        self.emit(
            ProviderStreamPayload::Lifecycle(LifecyclePayload {
                state: StreamLifecycleState::Interrupted,
                detail: Some(detail.into()),
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn message_start(&mut self, model: Option<String>) -> bool {
        self.emit(
            ProviderStreamPayload::MessageStart(MessageStartPayload {
                role: StreamMessageRole::Assistant,
                model,
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn message_delta(&mut self, text: impl Into<String>) -> bool {
        self.emit(
            ProviderStreamPayload::MessageDelta(MessageDeltaPayload {
                text: text.into(),
                channel: Some(StreamChannel::Assistant),
            }),
            Sensitivity::Confidential,
        )
        .await
    }

    pub(crate) async fn usage(&mut self, usage: StreamUsage) -> bool {
        self.emit(
            ProviderStreamPayload::UsageUpdate(UsageUpdatePayload { usage }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn rate_limited(&mut self, retry_after_ms: Option<u64>) -> bool {
        self.emit(
            ProviderStreamPayload::RateLimitUpdate(RateLimitUpdatePayload {
                status: RateLimitStatus::Limited,
                scope: "provider".to_string(),
                retry_after_ms,
                reset_at: None,
                limit: None,
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn warning(&mut self, code: &str, message: impl Into<String>) -> bool {
        self.emit(
            ProviderStreamPayload::Warning(WarningPayload {
                code: code.to_string(),
                message: message.into(),
                retryable: None,
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn cancelled(
        &mut self,
        reason: CancellationReason,
        partial_output_preserved: bool,
    ) -> bool {
        self.emit(
            ProviderStreamPayload::Cancelled(CancelledPayload {
                reason,
                final_state: CancellationFinalState::Cancelled,
                partial_output_preserved,
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn error(&mut self, error: &ProviderError) -> bool {
        self.emit(
            ProviderStreamPayload::Error(godmode_types::ErrorPayload {
                error: error.to_stream_error(),
            }),
            Sensitivity::Internal,
        )
        .await
    }

    pub(crate) async fn completed(
        &mut self,
        finish_reason: CompletedFinishReason,
        usage: Option<StreamUsage>,
    ) -> bool {
        self.emit(
            ProviderStreamPayload::Completed(CompletedPayload {
                finish_reason,
                usage,
            }),
            Sensitivity::Internal,
        )
        .await
    }
}

pub(crate) fn token_usage(
    input: Option<u64>,
    output: Option<u64>,
    cached_input: Option<u64>,
    reasoning_output: Option<u64>,
) -> StreamTokenUsage {
    StreamTokenUsage {
        input,
        output,
        total: match (input, output) {
            (Some(input), Some(output)) => Some(input.saturating_add(output)),
            (input, None) => input,
            (None, output) => output,
        },
        cached_input,
        cache_write: None,
        reasoning_output,
    }
}

pub(crate) fn usage_with_cost(
    source: StreamUsageSource,
    tokens: Option<StreamTokenUsage>,
    cost: Option<StreamCost>,
) -> StreamUsage {
    StreamUsage {
        source,
        scope: StreamUsageScope::Turn,
        tokens,
        actions: None,
        cost,
    }
}

pub(crate) fn local_zero_cost() -> StreamCost {
    StreamCost {
        cost_micro_usd: Some(0),
        cost_status: CostStatus::Reported,
        unit: Some(StreamCostUnit::Usd),
        basis: StreamCostBasis::LocalNoVendorCharge,
        pricing_version: Some(LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION.to_string()),
    }
}
