use crate::descriptor::{
    CapabilitySupport, CostModelDescriptor, ModelDescriptor, ModelInfoSource, OfferKind,
    ProtocolKind, ProviderCapabilities, ProviderDescriptor,
};
use crate::emitter::{emit_cancellation, token_usage, usage_with_cost, NormalizedStreamEmitter};
use crate::error::ProviderError;
use crate::{CompletionRequest, ModelProvider, ProviderStream};
use async_trait::async_trait;
use godmode_core::{CancellationHandle, MessageRole};
use godmode_types::{
    CompletedFinishReason, CostStatus, StreamCost, StreamCostBasis, StreamCostUnit, StreamUsage,
    StreamUsageSource,
};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::sleep;
use tokio_stream::wrappers::ReceiverStream;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockScenario {
    Success,
    Interrupted { after_deltas: usize },
    RateLimited { retry_after_ms: Option<u64> },
    MalformedStream,
    CostUnknown,
    CostSubscription,
    CostQuota,
}

pub struct MockProvider {
    id: String,
    descriptor: ProviderDescriptor,
    models: Vec<ModelDescriptor>,
    chunk_delay: Duration,
    scenario: MockScenario,
}

impl MockProvider {
    pub fn new(id: impl Into<String>, chunk_delay: Duration) -> Self {
        Self::with_scenario(id, chunk_delay, MockScenario::Success)
    }

    pub fn with_scenario(
        id: impl Into<String>,
        chunk_delay: Duration,
        scenario: MockScenario,
    ) -> Self {
        let id = id.into();
        let models = vec![
            mock_model(&id, "mock-small", "Mock Small", Some(32_000), Some(4_000)),
            mock_model(&id, "mock-large", "Mock Large", Some(200_000), Some(8_000)),
        ];
        let descriptor = ProviderDescriptor {
            provider_id: id.clone(),
            family: "mock".to_string(),
            offer: "mock-fixture".to_string(),
            profile: "test".to_string(),
            kind: OfferKind::MockFixture,
            display_name: "Mock provider fixture".to_string(),
            protocol: ProtocolKind::Mock,
            capabilities: ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::yes(),
                reasoning: CapabilitySupport::yes(),
                cancellation: CapabilitySupport::yes(),
                resume: CapabilitySupport::no("mock fixture is stateless"),
                usage: CapabilitySupport::yes(),
                cost: CapabilitySupport::yes(),
                rate_limit_visibility: CapabilitySupport::yes(),
                model_discovery: CapabilitySupport::yes(),
                structured_output: CapabilitySupport::Unknown,
                vision_input: CapabilitySupport::Unknown,
            },
            cost_model: CostModelDescriptor {
                basis: StreamCostBasis::Unknown,
                default_status: CostStatus::Unknown,
                unit: Some(StreamCostUnit::UnknownUnit),
                pricing_version: None,
                explanation: Some("scenario-driven mock cost semantics".to_string()),
            },
            endpoint_region_required: false,
            supports_offline: true,
            documentation_urls: Vec::new(),
            extensions: BTreeMap::new(),
        };
        Self {
            id,
            descriptor,
            models,
            chunk_delay,
            scenario,
        }
    }

    pub fn echo() -> Self {
        Self::new("mock", Duration::from_millis(5))
    }
}

fn mock_model(
    provider: &str,
    model_id: &str,
    display_name: &str,
    context_window: Option<u32>,
    max_output_tokens: Option<u32>,
) -> ModelDescriptor {
    let mut model = ModelDescriptor::new(
        provider,
        model_id,
        display_name,
        ModelInfoSource::MockFixture,
    );
    model.context_window = context_window;
    model.max_output_tokens = max_output_tokens;
    model.streaming = CapabilitySupport::yes();
    model.tools = CapabilitySupport::yes();
    model.reasoning = CapabilitySupport::yes();
    model
}

#[async_trait]
impl ModelProvider for MockProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn descriptor(&self) -> &ProviderDescriptor {
        &self.descriptor
    }

    fn models(&self) -> &[ModelDescriptor] {
        &self.models
    }

    async fn stream_completion(
        &self,
        request: CompletionRequest,
        cancel: CancellationHandle,
    ) -> Result<ProviderStream, ProviderError> {
        if !self
            .models
            .iter()
            .any(|model| model.model_id == request.model.model_id)
        {
            return Err(ProviderError::UnsupportedModel {
                provider: self.id.clone(),
                model: request.model.model_id,
            });
        }

        let prompt = request
            .messages
            .iter()
            .rev()
            .find(|message| message.role == MessageRole::User)
            .map(|message| message.content.clone())
            .unwrap_or_else(|| "empty prompt".to_string());
        let input_len: usize = request
            .messages
            .iter()
            .map(|message| message.content.len())
            .sum();
        let response = format!(
            "Mock provider received {} characters. First request slice: {}",
            input_len,
            prompt.chars().take(96).collect::<String>()
        );
        let pieces = chunk_response(&response);
        let delay = self.chunk_delay;
        let scenario = self.scenario.clone();
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut emitter = NormalizedStreamEmitter::new(
                tx,
                request.turn_id.to_string(),
                request.provider_session_id.to_string(),
                "mock",
                "mock-fixture",
            );
            if !emitter
                .lifecycle_started(Some("mock stream started".to_string()))
                .await
            {
                return;
            }

            match scenario {
                MockScenario::RateLimited { retry_after_ms } => {
                    emitter.rate_limited(retry_after_ms).await;
                    emitter
                        .error(&ProviderError::RateLimited {
                            retry_after_ms,
                            message: "mock rate limit fixture".to_string(),
                        })
                        .await;
                    return;
                }
                MockScenario::MalformedStream => {
                    emitter
                        .warning(
                            "mock-malformed-stream",
                            "mock fixture is simulating a malformed provider frame",
                        )
                        .await;
                    emitter
                        .error(&ProviderError::MalformedStream {
                            detail: "mock malformed stream fixture".to_string(),
                        })
                        .await;
                    return;
                }
                _ => {}
            }

            emitter
                .message_start(Some(request.model.model_id.clone()))
                .await;
            let mut output_len = 0usize;
            let interruption_after = match scenario {
                MockScenario::Interrupted { after_deltas } => Some(after_deltas),
                _ => None,
            };
            let cancel_token = cancel.cancellation_token();
            for (index, piece) in pieces.iter().enumerate() {
                let cancelled = tokio::select! {
                    _ = cancel_token.cancelled() => true,
                    _ = sleep(delay) => false,
                };
                if cancelled {
                    emit_cancellation(&mut emitter, &cancel, output_len > 0).await;
                    return;
                }

                output_len += piece.len();
                if !emitter.message_delta(piece.clone()).await {
                    return;
                }
                if interruption_after.is_some_and(|after| index + 1 >= after) {
                    emitter
                        .lifecycle_interrupted("mock fixture interrupted the stream")
                        .await;
                    emitter
                        .error(&ProviderError::StreamInterrupted {
                            message: "mock stream interrupted after partial output".to_string(),
                            partial_output_preserved: output_len > 0,
                        })
                        .await;
                    return;
                }
            }

            let input_tokens = (input_len / 4) as u64;
            let output_tokens = (output_len / 4) as u64;
            let tokens = token_usage(Some(input_tokens), Some(output_tokens), Some(0), None);
            let usage = mock_usage(&scenario, tokens);
            emitter.usage(usage.clone()).await;
            emitter
                .completed(CompletedFinishReason::Stop, Some(usage))
                .await;
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}

fn mock_usage(scenario: &MockScenario, tokens: godmode_types::StreamTokenUsage) -> StreamUsage {
    let cost = match scenario {
        MockScenario::CostUnknown => Some(StreamCost {
            cost_micro_usd: None,
            cost_status: CostStatus::Unknown,
            unit: Some(StreamCostUnit::UnknownUnit),
            basis: StreamCostBasis::Unknown,
            pricing_version: None,
        }),
        MockScenario::CostSubscription => Some(StreamCost {
            cost_micro_usd: None,
            cost_status: CostStatus::Subscription,
            unit: Some(StreamCostUnit::PlanCredit),
            basis: StreamCostBasis::SubscriptionOrPlanIncluded,
            pricing_version: None,
        }),
        MockScenario::CostQuota => Some(StreamCost {
            cost_micro_usd: None,
            cost_status: CostStatus::Quota,
            unit: Some(StreamCostUnit::OpenrouterCredit),
            basis: StreamCostBasis::Unknown,
            pricing_version: None,
        }),
        _ => None,
    };
    usage_with_cost(StreamUsageSource::Estimated, Some(tokens), cost)
}

fn chunk_response(response: &str) -> Vec<String> {
    const CHUNK_SIZE: usize = 32;
    let mut chunks = Vec::new();
    let mut current = String::new();
    for character in response.chars() {
        current.push(character);
        if current.len() >= CHUNK_SIZE {
            chunks.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}
