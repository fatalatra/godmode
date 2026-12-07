mod anthropic;
mod descriptor;
mod emitter;
mod error;
mod http;
mod mock;
mod ollama;
mod openai_compatible;
mod openai_responses;

use async_trait::async_trait;
use futures_core::Stream;
use godmode_core::{CancellationHandle, MessageRole};
use godmode_types::ProviderStreamEvent;
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::sync::Arc;

pub use anthropic::{
    AnthropicAuthScheme, AnthropicConfig, AnthropicProvider, ANTHROPIC_BASE_URL, ANTHROPIC_VERSION,
};
pub use descriptor::{
    CapabilitySupport, CostModelDescriptor, HealthReport, ModelDescriptor, ModelInfoSource,
    OfferKind, ProtocolKind, ProviderAccountConfig, ProviderCapabilities, ProviderDescriptor,
};
pub use error::{ProviderError, TimeoutPhase};
pub use godmode_types::{ProviderSessionId, SecretReference, TurnId};
pub use http::{redact_text, HttpClientConfig};
pub use mock::{MockProvider, MockScenario};
pub use ollama::{OllamaProvider, DEFAULT_OLLAMA_BASE_URL};
pub use openai_compatible::{
    OpenAiCompatibleConfig, OpenAiCompatibleProvider, SecretResolver, UsageCostProfile,
    OPENROUTER_BASE_URL,
};
pub use openai_responses::{
    OpenAiResponsesConfig, OpenAiResponsesProvider, OPENAI_RESPONSES_BASE_URL,
};

pub type ProviderHttpClient = reqwest::Client;
pub type ProviderSseEvent = eventsource_stream::Event;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompletionRequest {
    pub turn_id: TurnId,
    pub provider_session_id: ProviderSessionId,
    pub model: ModelDescriptor,
    pub messages: Vec<ChatMessage>,
    pub max_output_tokens: Option<u32>,
    pub temperature: Option<f32>,
}

pub type ProviderStream =
    Pin<Box<dyn Stream<Item = Result<ProviderStreamEvent, ProviderError>> + Send>>;

pub fn empty_provider_stream() -> ProviderStream {
    Box::pin(futures_util::stream::empty())
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn id(&self) -> &str;

    fn descriptor(&self) -> &ProviderDescriptor;

    /// Configured HTTP endpoint when the provider has one. Local CLI/in-process
    /// providers may return none; this is display/diagnostic metadata only.
    fn endpoint(&self) -> Option<String> {
        None
    }

    /// Static or previously configured model inventory. Live-capable adapters expose
    /// discovery through `list_models`; an empty slice means no static inventory is known.
    fn models(&self) -> &[ModelDescriptor];

    /// Cheap non-generative provider health probe. Implementations should use model/key
    /// metadata endpoints rather than paid generation.
    async fn health(&self) -> HealthReport {
        HealthReport::unknown("health probing is not implemented for this provider")
    }

    /// Live model discovery when the provider supports it. The default returns the
    /// static inventory and does not pretend unknown live capabilities were probed.
    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        Ok(self.models().to_vec())
    }

    async fn stream_completion(
        &self,
        request: CompletionRequest,
        cancel: CancellationHandle,
    ) -> Result<ProviderStream, ProviderError>;
}

#[derive(Default)]
pub struct ProviderRegistry {
    providers: std::collections::HashMap<String, Arc<dyn ModelProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, provider: Arc<dyn ModelProvider>) -> Result<(), ProviderError> {
        let id = provider.id().to_string();
        if self.providers.contains_key(&id) {
            return Err(ProviderError::DuplicateProvider(id));
        }
        self.providers.insert(id, provider);
        Ok(())
    }

    pub fn provider(&self, id: &str) -> Result<Arc<dyn ModelProvider>, ProviderError> {
        self.providers
            .get(id)
            .cloned()
            .ok_or_else(|| ProviderError::MissingProvider(id.to_string()))
    }

    pub fn providers(&self) -> Vec<Arc<dyn ModelProvider>> {
        let mut providers: Vec<_> = self.providers.values().cloned().collect();
        providers.sort_by(|left, right| left.id().cmp(right.id()));
        providers
    }

    pub fn models(&self) -> Vec<ModelDescriptor> {
        let mut models: Vec<_> = self
            .providers
            .values()
            .flat_map(|provider| provider.models().to_vec())
            .collect();
        models.sort_by(|left, right| {
            (&left.provider, &left.model_id).cmp(&(&right.provider, &right.model_id))
        });
        models
    }

    pub fn find_model(&self, provider_id: &str, model_id: &str) -> Option<ModelDescriptor> {
        self.providers.get(provider_id).and_then(|provider| {
            provider
                .models()
                .iter()
                .find(|model| model.model_id == model_id)
                .cloned()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use godmode_types::{
        CancellationReason, CancellationTokenState, CompletedFinishReason, CostStatus,
        ProviderStreamPayload,
    };
    use std::time::Duration;
    use tokio_stream::StreamExt;

    fn request(model: ModelDescriptor, prompt: &str) -> CompletionRequest {
        CompletionRequest {
            turn_id: TurnId::new(),
            provider_session_id: ProviderSessionId::new(),
            model,
            messages: vec![ChatMessage::user(prompt)],
            max_output_tokens: None,
            temperature: None,
        }
    }

    fn cancellation() -> CancellationHandle {
        CancellationHandle::new(godmode_core::CancellationTarget::Turn, "test-turn", 1)
    }

    #[test]
    fn registry_registers_and_finds_models() {
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(MockProvider::echo())).unwrap();
        let model = registry.find_model("mock", "mock-small").unwrap();
        assert_eq!(model.provider, "mock");
        assert_eq!(registry.models().len(), 2);
    }

    #[test]
    fn registry_rejects_duplicate_provider_ids() {
        let mut registry = ProviderRegistry::new();
        registry.register(Arc::new(MockProvider::echo())).unwrap();
        let error = registry
            .register(Arc::new(MockProvider::echo()))
            .unwrap_err();
        assert_eq!(error, ProviderError::DuplicateProvider("mock".to_string()));
    }

    #[tokio::test]
    async fn mock_provider_streams_normalized_usage_and_completion() {
        let provider = MockProvider::echo();
        let model = provider.models()[0].clone();
        let mut stream = provider
            .stream_completion(request(model, "inspect this repository"), cancellation())
            .await
            .unwrap();
        let mut saw_delta = false;
        let mut saw_usage = false;
        let mut finished = false;
        let mut terminal_count = 0;
        let mut last_sequence = None;
        while let Some(event) = stream.next().await {
            let event = event.unwrap();
            event.validate_type_payload_alignment().unwrap();
            if event.event_type.is_terminal_truth() {
                terminal_count += 1;
            }
            if let Some(previous) = last_sequence {
                assert!(event.sequence > previous);
            }
            last_sequence = Some(event.sequence);
            match event.payload {
                ProviderStreamPayload::MessageDelta(_) => saw_delta = true,
                ProviderStreamPayload::UsageUpdate(payload) => {
                    saw_usage = true;
                    assert!(payload.usage.tokens.unwrap().input.unwrap() > 0);
                }
                ProviderStreamPayload::Completed(payload) => {
                    finished = true;
                    assert_eq!(payload.finish_reason, CompletedFinishReason::Stop);
                }
                _ => {}
            }
        }
        assert!(saw_delta);
        assert!(saw_usage);
        assert!(finished);
        assert_eq!(terminal_count, 1);
    }

    #[tokio::test]
    async fn cancellation_stops_stream_with_cancelled_terminal_event() {
        for reason in [CancellationReason::UserCancel, CancellationReason::Timeout] {
            let provider = MockProvider::new("mock", Duration::from_millis(25));
            let model = provider.models()[0].clone();
            let cancel = cancellation();
            let mut stream = provider
                .stream_completion(request(model, "a long running prompt"), cancel.clone())
                .await
                .unwrap();
            cancel.cancel(reason);
            let mut cancelled = false;
            while let Some(event) = stream.next().await {
                if let Ok(event) = event {
                    if matches!(
                        event.payload,
                        ProviderStreamPayload::Cancelled(ref payload)
                            if payload.reason == reason
                    ) {
                        cancelled = true;
                    }
                }
            }
            assert!(cancelled);
            assert_eq!(cancel.state(), CancellationTokenState::Cancelled);
        }
    }

    #[tokio::test]
    async fn mock_interruption_rate_limit_and_malformed_scenarios_are_terminal() {
        for scenario in [
            MockScenario::Interrupted { after_deltas: 1 },
            MockScenario::RateLimited {
                retry_after_ms: Some(250),
            },
            MockScenario::MalformedStream,
        ] {
            let provider = MockProvider::with_scenario("mock", Duration::from_millis(1), scenario);
            let model = provider.models()[0].clone();
            let mut stream = provider
                .stream_completion(request(model, "scenario prompt"), cancellation())
                .await
                .unwrap();
            let mut saw_terminal_error = false;
            while let Some(event) = stream.next().await {
                let event = event.unwrap();
                event.validate_type_payload_alignment().unwrap();
                if matches!(event.payload, ProviderStreamPayload::Error(_)) {
                    saw_terminal_error = true;
                }
            }
            assert!(saw_terminal_error);
        }
    }

    #[tokio::test]
    async fn mock_cost_states_preserve_unknown_subscription_and_quota() {
        for (scenario, expected) in [
            (MockScenario::CostUnknown, CostStatus::Unknown),
            (MockScenario::CostSubscription, CostStatus::Subscription),
            (MockScenario::CostQuota, CostStatus::Quota),
        ] {
            let provider = MockProvider::with_scenario("mock", Duration::from_millis(1), scenario);
            let model = provider.models()[0].clone();
            let mut stream = provider
                .stream_completion(request(model, "cost prompt"), cancellation())
                .await
                .unwrap();
            let mut observed = None;
            while let Some(event) = stream.next().await {
                let event = event.unwrap();
                if let ProviderStreamPayload::UsageUpdate(payload) = event.payload {
                    observed = payload
                        .usage
                        .cost
                        .map(|cost| (cost.cost_status, cost.cost_micro_usd));
                }
            }
            assert_eq!(observed, Some((expected, None)));
        }
    }
}
