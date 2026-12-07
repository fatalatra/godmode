pub mod checks;
pub mod evidence;
pub mod process;

use godmode_core::{CancellationHandle, CancellationTarget, TurnId};
use godmode_providers::{
    ChatMessage, CompletionRequest, ProviderError, ProviderRegistry, ProviderSessionId,
    ProviderStream,
};
use godmode_types::CancellationReason;
use std::sync::Arc;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub use checks::{CheckProfile, CheckRetryPolicy, CheckRunOutcome, CheckRunner, CheckStatus};
pub use evidence::{EvidenceStoreError, RuntimeEvidenceInput, RuntimeEvidenceStore};
pub use process::{
    CappedOutput, ProcessCancellation, ProcessCleanupMode, ProcessCompletionKind,
    ProcessEvidenceContext, ProcessExecutionError, ProcessExecutionOutcome,
    ProcessExecutionRequest, ProcessExecutor, ProcessProfile,
};

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("model `{model}` is not available from provider `{provider}`")]
    MissingModel { provider: String, model: String },
}

pub struct TurnRuntime {
    registry: Arc<ProviderRegistry>,
}

impl TurnRuntime {
    pub fn new(registry: Arc<ProviderRegistry>) -> Self {
        Self { registry }
    }

    pub fn registry(&self) -> &ProviderRegistry {
        &self.registry
    }

    pub async fn begin_turn(
        &self,
        provider_id: &str,
        model_id: &str,
        messages: Vec<ChatMessage>,
    ) -> Result<RunningTurn, RuntimeError> {
        let turn_id = TurnId::new();
        let cancel = CancellationHandle::new(CancellationTarget::Turn, turn_id.to_string(), 1);
        self.begin_turn_with_cancellation(provider_id, model_id, messages, turn_id, cancel)
            .await
    }

    pub async fn begin_turn_with_cancellation(
        &self,
        provider_id: &str,
        model_id: &str,
        messages: Vec<ChatMessage>,
        turn_id: TurnId,
        cancel: CancellationHandle,
    ) -> Result<RunningTurn, RuntimeError> {
        let provider = self.registry.provider(provider_id)?;
        let model = match self.registry.find_model(provider_id, model_id) {
            Some(model) => model,
            None => provider
                .list_models()
                .await?
                .into_iter()
                .find(|model| model.model_id == model_id)
                .ok_or_else(|| RuntimeError::MissingModel {
                    provider: provider_id.to_string(),
                    model: model_id.to_string(),
                })?,
        };
        let request = CompletionRequest {
            turn_id: turn_id.clone(),
            provider_session_id: ProviderSessionId::new(),
            model,
            messages,
            max_output_tokens: None,
            temperature: None,
        };
        let stream = provider.stream_completion(request, cancel.clone()).await?;
        Ok(RunningTurn {
            id: turn_id,
            cancel,
            stream,
        })
    }
}

pub struct RunningTurn {
    pub id: TurnId,
    cancel: CancellationHandle,
    pub stream: ProviderStream,
}

impl RunningTurn {
    pub fn cancel(&self, reason: CancellationReason) {
        self.cancel.cancel(reason);
    }

    pub fn cancellation_token(&self) -> CancellationToken {
        self.cancel.cancellation_token()
    }

    pub fn cancellation_handle(&self) -> &CancellationHandle {
        &self.cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use godmode_providers::MockProvider;
    use godmode_types::{
        CancellationReason, CancellationTokenState, CompletedFinishReason, ProviderStreamPayload,
    };
    use std::time::Duration;
    use tokio_stream::StreamExt;

    fn runtime() -> TurnRuntime {
        let mut registry = ProviderRegistry::new();
        registry
            .register(Arc::new(MockProvider::new(
                "mock",
                Duration::from_millis(10),
            )))
            .unwrap();
        TurnRuntime::new(Arc::new(registry))
    }

    #[tokio::test]
    async fn runtime_starts_streaming_turn() {
        let runtime = runtime();
        let mut turn = runtime
            .begin_turn(
                "mock",
                "mock-small",
                vec![ChatMessage::user("hello runtime")],
            )
            .await
            .unwrap();
        let mut saw_finish = false;
        while let Some(event) = turn.stream.next().await {
            if matches!(
                event,
                Ok(ref stream_event) if matches!(
                    &stream_event.payload,
                    ProviderStreamPayload::Completed(payload)
                        if payload.finish_reason == CompletedFinishReason::Stop
                )
            ) {
                saw_finish = true;
            }
        }
        assert!(saw_finish);
    }

    #[tokio::test]
    async fn running_turn_exposes_cancellation() {
        let runtime = runtime();
        let mut turn = runtime
            .begin_turn(
                "mock",
                "mock-small",
                vec![ChatMessage::user("cancel this turn")],
            )
            .await
            .unwrap();
        turn.cancel(CancellationReason::UserCancel);
        let mut saw_cancelled_finish = false;
        while let Some(event) = turn.stream.next().await {
            if matches!(
                event,
                Ok(ref stream_event) if matches!(
                    &stream_event.payload,
                    ProviderStreamPayload::Cancelled(payload)
                        if payload.reason == CancellationReason::UserCancel
                )
            ) {
                saw_cancelled_finish = true;
            }
        }
        assert!(saw_cancelled_finish);
        assert_eq!(
            turn.cancellation_handle().state(),
            CancellationTokenState::Cancelled
        );
    }
}
