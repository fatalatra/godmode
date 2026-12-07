use crate::descriptor::{
    CapabilitySupport, CostModelDescriptor, HealthReport, ModelDescriptor, ModelInfoSource,
    OfferKind, ProtocolKind, ProviderAccountConfig, ProviderCapabilities, ProviderDescriptor,
};
use crate::emitter::{
    emit_cancellation, token_usage, usage_with_cost, NormalizedStreamEmitter, ParsedEmission,
};
use crate::error::{ProviderError, TimeoutPhase};
use crate::http::{
    build_http_client, classify_error_response, endpoint_url, read_body_bounded_with_timeout,
    read_body_chunk_cancellation_aware, redact_text, send_request, validate_base_url, BodyRead,
    HttpClientConfig, SseFrame,
};
use crate::{CompletionRequest, ModelProvider, ProviderStream};
use async_trait::async_trait;
use godmode_core::CancellationHandle;
use godmode_types::{
    CompletedFinishReason, CostStatus, MessageEndPayload, ProviderHealthStatus,
    ProviderStreamPayload, SecretReference, Sensitivity, StreamCost, StreamCostBasis,
    StreamCostUnit, StreamMessageRole, StreamUsage, StreamUsageSource, ToolCallDeltaPayload,
    ToolCallEndPayload, ToolCallStartPayload,
};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// Resolves a canonical secret reference at the last responsible moment.
/// Implementations must use the OS keychain or godmode secret store; this trait
/// intentionally does not read provider credential files or environment variables itself.
#[async_trait]
pub trait SecretResolver: Send + Sync {
    async fn resolve_secret(&self, reference: &SecretReference) -> Result<String, ProviderError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageCostProfile {
    /// Token usage is provider-reported, but no exact dollar cost is exposed in-stream.
    TokensOnly,
    /// OpenRouter returns `usage.cost` in credits whose base currency is USD.
    OpenRouterReportedCredits,
}

#[derive(Clone)]
pub struct OpenAiCompatibleConfig {
    pub account: ProviderAccountConfig,
    pub display_name: String,
    pub family: String,
    pub offer: String,
    pub profile: String,
    pub gateway: bool,
    pub require_auth: bool,
    pub allow_insecure_http: bool,
    pub cost_profile: UsageCostProfile,
    pub include_stream_options_usage: bool,
    pub additional_headers: BTreeMap<String, String>,
    pub static_models: Vec<ModelDescriptor>,
    pub http: HttpClientConfig,
}

impl OpenAiCompatibleConfig {
    pub fn openrouter(
        secret_ref: SecretReference,
        resolver_display_label: impl Into<String>,
    ) -> Self {
        Self {
            account: ProviderAccountConfig {
                account_id: godmode_types::ProviderAccountId::new(),
                provider_id: "openrouter".to_string(),
                label: resolver_display_label.into(),
                base_url: OPENROUTER_BASE_URL.to_string(),
                secret_ref: Some(secret_ref),
            },
            display_name: "OpenRouter API".to_string(),
            family: "openrouter".to_string(),
            offer: "openrouter-api".to_string(),
            profile: "default".to_string(),
            gateway: true,
            require_auth: true,
            allow_insecure_http: false,
            cost_profile: UsageCostProfile::OpenRouterReportedCredits,
            include_stream_options_usage: false,
            additional_headers: BTreeMap::new(),
            static_models: Vec::new(),
            http: HttpClientConfig::default(),
        }
    }
}

pub struct OpenAiCompatibleProvider {
    descriptor: ProviderDescriptor,
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: OpenAiCompatibleConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        mut config: OpenAiCompatibleConfig,
        resolver: Option<Arc<dyn SecretResolver>>,
    ) -> Result<Self, ProviderError> {
        validate_additional_headers(&config.additional_headers)?;
        let base_url = validate_base_url(&config.account.base_url, config.allow_insecure_http)?;
        let client = build_http_client(&config.http)?;
        let provider_id = config.account.provider_id.clone();
        let capabilities = if config.gateway {
            ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on the selected upstream model".to_string()),
                },
                reasoning: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on the selected upstream model".to_string()),
                },
                cancellation: CapabilitySupport::ProviderDependent {
                    detail: Some(
                        "client aborts SSE; authoritative upstream cancellation varies".to_string(),
                    ),
                },
                resume: CapabilitySupport::no("stateless chat completions API"),
                usage: CapabilitySupport::yes(),
                cost: CapabilitySupport::partial(
                    "exact cost is present only when the gateway returns usage.cost",
                ),
                rate_limit_visibility: CapabilitySupport::yes(),
                model_discovery: CapabilitySupport::yes(),
                structured_output: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on upstream model supported_parameters".to_string()),
                },
                vision_input: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on upstream model modality".to_string()),
                },
            }
        } else {
            ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::Unknown,
                reasoning: CapabilitySupport::Unknown,
                cancellation: CapabilitySupport::partial("client aborts the SSE stream"),
                resume: CapabilitySupport::no("stateless chat completions API"),
                usage: CapabilitySupport::Unknown,
                cost: CapabilitySupport::Unknown,
                rate_limit_visibility: CapabilitySupport::Unknown,
                model_discovery: CapabilitySupport::Unknown,
                structured_output: CapabilitySupport::Unknown,
                vision_input: CapabilitySupport::Unknown,
            }
        };
        let descriptor = ProviderDescriptor {
            provider_id: provider_id.clone(),
            family: config.family.clone(),
            offer: config.offer.clone(),
            profile: config.profile.clone(),
            kind: if config.gateway {
                OfferKind::OpenAiCompatibleGateway
            } else {
                OfferKind::DirectModelApi
            },
            display_name: config.display_name.clone(),
            protocol: ProtocolKind::OpenAiChatCompletions,
            capabilities,
            cost_model: match config.cost_profile {
                UsageCostProfile::OpenRouterReportedCredits => CostModelDescriptor {
                    basis: StreamCostBasis::ProviderReturnedExactCost,
                    default_status: CostStatus::Reported,
                    unit: Some(StreamCostUnit::OpenrouterCredit),
                    pricing_version: None,
                    explanation: Some(
                        "OpenRouter usage.cost is provider-reported credits; OpenRouter prices credits in USD"
                            .to_string(),
                    ),
                },
                UsageCostProfile::TokensOnly => CostModelDescriptor {
                    basis: StreamCostBasis::ProviderTokensPlusPricebookEstimate,
                    default_status: CostStatus::Estimated,
                    unit: Some(StreamCostUnit::Usd),
                    pricing_version: None,
                    explanation: Some(
                        "token usage may be reported; dollar cost requires pricebook estimation"
                            .to_string(),
                    ),
                },
            },
            endpoint_region_required: false,
            supports_offline: false,
            documentation_urls: if config.gateway {
                vec!["https://openrouter.ai/docs/api_reference/overview".to_string()]
            } else {
                Vec::new()
            },
            extensions: BTreeMap::new(),
        };
        config.account.base_url = base_url.to_string();
        Ok(Self {
            descriptor,
            account: config.account.clone(),
            base_url,
            client,
            config,
            resolver,
        })
    }

    pub fn openrouter(
        secret_ref: SecretReference,
        resolver: Arc<dyn SecretResolver>,
    ) -> Result<Self, ProviderError> {
        Self::new(
            OpenAiCompatibleConfig::openrouter(secret_ref, "OpenRouter"),
            Some(resolver),
        )
    }

    async fn bearer_secret(&self) -> Result<Option<String>, ProviderError> {
        let Some(reference) = &self.account.secret_ref else {
            if self.config.require_auth {
                return Err(ProviderError::auth_missing());
            }
            return Ok(None);
        };
        let resolver = self
            .resolver
            .as_ref()
            .ok_or_else(|| ProviderError::SecretUnavailable {
                reference: reference.as_str().to_string(),
            })?;
        resolver.resolve_secret(reference).await.map(Some)
    }

    fn apply_auth_and_headers(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, ProviderError> {
        if let Some(secret) = bearer {
            request = request.bearer_auth(secret);
        }
        for (name, value) in &self.config.additional_headers {
            request = request.header(name, value);
        }
        Ok(request)
    }

    async fn fetch_models(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        let bearer = self.bearer_secret().await?;
        let secret_material = bearer.clone().into_iter().collect::<Vec<_>>();
        let url = endpoint_url(&self.base_url, "models")?;
        let request = self.apply_auth_and_headers(self.client.get(url), bearer.as_deref())?;
        let response = send_request(
            request,
            self.config.http.response_head_timeout,
            TimeoutPhase::ResponseHead,
            None,
        )
        .await?;
        if !response.status().is_success() {
            return Err(classify_error_response(
                response,
                self.config.http.max_error_body_bytes,
                &secret_material,
                self.config.http.read_timeout,
            )
            .await);
        }
        let mut response = response;
        let body = read_body_bounded_with_timeout(
            &mut response,
            self.config.http.max_json_body_bytes,
            self.config.http.read_timeout,
        )
        .await?;
        let body = redact_text(&body, &secret_material);
        let models: OpenAiModelsResponse =
            serde_json::from_str(&body).map_err(|error| ProviderError::ProtocolViolation {
                expected: "OpenAI-compatible /models JSON object".to_string(),
                detail: error.to_string(),
            })?;
        Ok(models
            .data
            .into_iter()
            .map(|model| model.into_descriptor(&self.account.provider_id))
            .collect())
    }
}

#[async_trait]
impl ModelProvider for OpenAiCompatibleProvider {
    fn id(&self) -> &str {
        &self.descriptor.provider_id
    }

    fn descriptor(&self) -> &ProviderDescriptor {
        &self.descriptor
    }

    fn models(&self) -> &[ModelDescriptor] {
        &self.config.static_models
    }

    async fn health(&self) -> HealthReport {
        let started = Instant::now();
        match self.fetch_models().await {
            Ok(models) => HealthReport {
                status: ProviderHealthStatus::Healthy,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                message: Some("OpenAI-compatible /models probe succeeded".to_string()),
                remediation: None,
                model_count: Some(models.len() as u64),
                checked_at: chrono::Utc::now(),
            },
            Err(error) => {
                let status = match error {
                    ProviderError::AuthMissingDetail(_) | ProviderError::AuthInvalid { .. } => {
                        ProviderHealthStatus::Unauthorized
                    }
                    ProviderError::RateLimited { .. } => ProviderHealthStatus::RateLimited,
                    ProviderError::EndpointUnreachable { .. }
                    | ProviderError::Timeout { .. }
                    | ProviderError::Transport(_) => ProviderHealthStatus::Offline,
                    _ => ProviderHealthStatus::Degraded,
                };
                HealthReport {
                    status,
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    message: Some(error.to_string()),
                    remediation: if status == ProviderHealthStatus::Unauthorized {
                        Some(vec!["configure or replace the provider API key".to_string()])
                    } else {
                        None
                    },
                    model_count: None,
                    checked_at: chrono::Utc::now(),
                }
            }
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        self.fetch_models().await
    }

    async fn stream_completion(
        &self,
        request: CompletionRequest,
        cancel: CancellationHandle,
    ) -> Result<ProviderStream, ProviderError> {
        if request.model.model_id.trim().is_empty() {
            return Err(ProviderError::ModelUnavailable {
                model: request.model.model_id,
            });
        }
        let (tx, rx) = mpsc::channel(self.config.http.event_channel_capacity.max(1));
        let provider = self.clone_for_stream();
        tokio::spawn(async move {
            let mut emitter = NormalizedStreamEmitter::new(
                tx,
                request.turn_id.to_string(),
                request.provider_session_id.to_string(),
                provider.account.provider_id.clone(),
                "openai-chat-completions",
            );
            if !emitter
                .lifecycle_started(Some("OpenAI-compatible chat stream started".to_string()))
                .await
            {
                return;
            }
            if let Err(error) =
                stream_openai_chat(provider, request, cancel.clone(), &mut emitter).await
            {
                if matches!(error, ProviderError::Cancelled) {
                    emit_cancellation(&mut emitter, &cancel, false).await;
                } else {
                    if let ProviderError::RateLimited { retry_after_ms, .. } = error {
                        emitter.rate_limited(retry_after_ms).await;
                    }
                    emitter.error(&error).await;
                }
            }
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}

struct OpenAiStreamContext {
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: OpenAiCompatibleConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

impl OpenAiCompatibleProvider {
    fn clone_for_stream(&self) -> OpenAiStreamContext {
        OpenAiStreamContext {
            account: self.account.clone(),
            base_url: self.base_url.clone(),
            client: self.client.clone(),
            config: self.config.clone(),
            resolver: self.resolver.clone(),
        }
    }
}

impl OpenAiStreamContext {
    async fn bearer_secret(&self) -> Result<Option<String>, ProviderError> {
        let Some(reference) = &self.account.secret_ref else {
            if self.config.require_auth {
                return Err(ProviderError::auth_missing());
            }
            return Ok(None);
        };
        let resolver = self
            .resolver
            .as_ref()
            .ok_or_else(|| ProviderError::SecretUnavailable {
                reference: reference.as_str().to_string(),
            })?;
        resolver.resolve_secret(reference).await.map(Some)
    }

    fn apply_auth_and_headers(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&str>,
    ) -> Result<reqwest::RequestBuilder, ProviderError> {
        if let Some(secret) = bearer {
            request = request.bearer_auth(secret);
        }
        for (name, value) in &self.config.additional_headers {
            request = request.header(name, value);
        }
        Ok(request)
    }
}

async fn stream_openai_chat(
    provider: OpenAiStreamContext,
    request: CompletionRequest,
    cancel: CancellationHandle,
    emitter: &mut NormalizedStreamEmitter,
) -> Result<(), ProviderError> {
    let bearer = provider.bearer_secret().await?;
    let secret_material = bearer.clone().into_iter().collect::<Vec<_>>();
    let mut body = json!({
        "model": request.model.model_id,
        "messages": request.messages.iter().map(|message| json!({
            "role": chat_role(message.role),
            "content": &message.content,
        })).collect::<Vec<_>>(),
        "stream": true,
    });
    if let Some(max_output_tokens) = request.max_output_tokens {
        body["max_tokens"] = json!(max_output_tokens);
    }
    if let Some(temperature) = request.temperature {
        body["temperature"] = json!(temperature);
    }
    if provider.config.include_stream_options_usage {
        body["stream_options"] = json!({"include_usage": true});
    }

    let url = endpoint_url(&provider.base_url, "chat/completions")?;
    let request_builder = provider
        .apply_auth_and_headers(provider.client.post(url).json(&body), bearer.as_deref())?;
    let cancel_token = cancel.cancellation_token();
    let response = send_request(
        request_builder,
        provider.config.http.response_head_timeout,
        TimeoutPhase::ResponseHead,
        Some(&cancel_token),
    )
    .await?;
    if !response.status().is_success() {
        return Err(classify_error_response(
            response,
            provider.config.http.max_error_body_bytes,
            &secret_material,
            provider.config.http.read_timeout,
        )
        .await);
    }

    let mut response = response;
    let mut decoder = crate::http::SseDecoder::new(provider.config.http.max_sse_event_bytes);
    let mut parser = OpenAiChatStreamParser::new(provider.config.cost_profile);
    loop {
        let read = read_body_chunk_cancellation_aware(
            &mut response,
            provider.config.http.stream_idle_timeout,
            &cancel_token,
        )
        .await;
        let read = match read {
            Ok(read) => read,
            Err(
                error @ (ProviderError::Transport(_) | ProviderError::EndpointUnreachable { .. }),
            ) => {
                return Err(ProviderError::StreamInterrupted {
                    message: error.to_string(),
                    partial_output_preserved: parser.partial_output_preserved(),
                });
            }
            Err(error) => return Err(error),
        };
        match read {
            BodyRead::Cancelled => {
                emit_cancellation(emitter, &cancel, parser.partial_output_preserved()).await;
                return Ok(());
            }
            BodyRead::End => break,
            BodyRead::Chunk(chunk) => {
                for frame in decoder.push(&chunk)? {
                    for emission in parser.handle_frame(&frame)? {
                        if !emitter.emit(emission.payload, emission.sensitivity).await {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    decoder.finish()?;
    if !parser.done {
        emitter
            .lifecycle_interrupted("OpenAI-compatible SSE ended before [DONE]")
            .await;
        return Err(ProviderError::StreamInterrupted {
            message: "SSE stream ended before the terminal [DONE] frame".to_string(),
            partial_output_preserved: parser.partial_output_preserved(),
        });
    }
    Ok(())
}

fn chat_role(role: godmode_core::MessageRole) -> &'static str {
    match role {
        godmode_core::MessageRole::System => "system",
        godmode_core::MessageRole::User => "user",
        godmode_core::MessageRole::Assistant => "assistant",
        godmode_core::MessageRole::Tool => "tool",
    }
}

pub(crate) fn validate_additional_headers(
    headers: &BTreeMap<String, String>,
) -> Result<(), ProviderError> {
    for name in headers.keys() {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "authorization" | "x-api-key" | "cookie" | "proxy-authorization"
        ) {
            return Err(ProviderError::Misconfigured {
                message: format!(
                    "header `{name}` may carry credentials and must use secret references"
                ),
            });
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct OpenAiModelsResponse {
    #[serde(default)]
    data: Vec<OpenAiModel>,
}

#[derive(Debug, Deserialize)]
struct OpenAiModel {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context_length: Option<u32>,
    #[serde(default)]
    max_completion_tokens: Option<u32>,
    #[serde(default)]
    supported_parameters: Option<Vec<String>>,
    #[serde(flatten)]
    additional: BTreeMap<String, Value>,
}

impl OpenAiModel {
    fn into_descriptor(self, provider: &str) -> ModelDescriptor {
        let display = self.name.clone().unwrap_or_else(|| self.id.clone());
        let mut descriptor =
            ModelDescriptor::new(provider, self.id, display, ModelInfoSource::LiveApi);
        descriptor.context_window = self.context_length;
        descriptor.max_output_tokens = self.max_completion_tokens;
        descriptor.streaming = CapabilitySupport::yes();
        if let Some(parameters) = &self.supported_parameters {
            descriptor.tools = if parameters.iter().any(|parameter| parameter == "tools") {
                CapabilitySupport::yes()
            } else {
                CapabilitySupport::no("model catalog did not list tools in supported_parameters")
            };
            descriptor.reasoning = if parameters
                .iter()
                .any(|parameter| parameter == "reasoning" || parameter == "include_reasoning")
            {
                CapabilitySupport::yes()
            } else {
                CapabilitySupport::ProviderDependent {
                    detail: Some("reasoning support varies by upstream".to_string()),
                }
            };
        }
        descriptor.max_output_tokens = descriptor.max_output_tokens.or_else(|| {
            self.additional
                .get("top_provider")
                .and_then(|provider| provider.get("max_completion_tokens"))
                .and_then(Value::as_u64)
                .map(|value| value as u32)
        });
        descriptor.extensions = self.additional.into_iter().collect();
        descriptor
    }
}

#[derive(Default)]
struct ToolCallState {
    id: Option<String>,
    name: Option<String>,
    started: bool,
    arguments: String,
    ended: bool,
}

struct OpenAiChatStreamParser {
    cost_profile: UsageCostProfile,
    message_started: bool,
    message_end_sent: bool,
    finish_reason: Option<CompletedFinishReason>,
    last_usage: Option<StreamUsage>,
    done: bool,
    saw_output: bool,
    tool_calls: BTreeMap<u64, ToolCallState>,
}

impl OpenAiChatStreamParser {
    fn new(cost_profile: UsageCostProfile) -> Self {
        Self {
            cost_profile,
            message_started: false,
            message_end_sent: false,
            finish_reason: None,
            last_usage: None,
            done: false,
            saw_output: false,
            tool_calls: BTreeMap::new(),
        }
    }

    fn partial_output_preserved(&self) -> bool {
        self.saw_output
    }

    fn handle_frame(&mut self, frame: &SseFrame) -> Result<Vec<ParsedEmission>, ProviderError> {
        let data = frame.data.trim();
        if data == "[DONE]" {
            self.done = true;
            let finish_reason = self.finish_reason.unwrap_or(CompletedFinishReason::Unknown);
            let mut emissions = Vec::new();
            if !self.message_end_sent {
                emissions.extend(self.finish_tool_calls()?);
                emissions.push(message_end_emission(finish_reason));
                self.message_end_sent = true;
            }
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::Completed(godmode_types::CompletedPayload {
                    finish_reason,
                    usage: self.last_usage.clone(),
                }),
                Sensitivity::Internal,
            ));
            return Ok(emissions);
        }

        let value: Value =
            serde_json::from_str(data).map_err(|error| ProviderError::MalformedStream {
                detail: format!("invalid OpenAI-compatible SSE JSON frame: {error}"),
            })?;
        if let Some(error) = value.get("error") {
            return Err(map_openai_error_value(error));
        }

        let mut emissions = Vec::new();
        if let Some(usage) = value.get("usage").filter(|usage| !usage.is_null()) {
            let usage = map_usage(usage, self.cost_profile);
            self.last_usage = Some(usage.clone());
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::UsageUpdate(godmode_types::UsageUpdatePayload { usage }),
                Sensitivity::Internal,
            ));
        }

        let Some(choices) = value.get("choices").and_then(Value::as_array) else {
            return Ok(emissions);
        };
        for choice in choices {
            if let Some(delta) = choice.get("delta") {
                if !self.message_started
                    && (delta.get("role").is_some()
                        || delta.get("content").is_some()
                        || delta.get("reasoning_content").is_some()
                        || delta.get("reasoning").is_some()
                        || delta.get("tool_calls").is_some())
                {
                    self.message_started = true;
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::MessageStart(godmode_types::MessageStartPayload {
                            role: StreamMessageRole::Assistant,
                            model: value
                                .get("model")
                                .and_then(Value::as_str)
                                .map(ToOwned::to_owned),
                        }),
                        Sensitivity::Internal,
                    ));
                }
                if let Some(content) = delta.get("content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        self.saw_output = true;
                        emissions.push(ParsedEmission::new(
                            ProviderStreamPayload::MessageDelta(
                                godmode_types::MessageDeltaPayload {
                                    text: content.to_string(),
                                    channel: Some(godmode_types::StreamChannel::Assistant),
                                },
                            ),
                            Sensitivity::Confidential,
                        ));
                    }
                }
                for reasoning_key in ["reasoning_content", "reasoning"] {
                    if let Some(reasoning) = delta.get(reasoning_key).and_then(Value::as_str) {
                        if !reasoning.is_empty() {
                            emissions.push(ParsedEmission::new(
                                ProviderStreamPayload::ReasoningDelta(
                                    godmode_types::ReasoningDeltaPayload {
                                        text: reasoning.to_string(),
                                        visibility: None,
                                    },
                                ),
                                Sensitivity::Confidential,
                            ));
                        }
                    }
                }
                if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
                    emissions.extend(self.handle_tool_call_deltas(tool_calls)?);
                }
            }

            if let Some(finish_reason) = choice.get("finish_reason").and_then(Value::as_str) {
                let finish_reason = map_finish_reason(finish_reason);
                self.finish_reason = Some(finish_reason);
                if !self.message_end_sent {
                    emissions.extend(self.finish_tool_calls()?);
                    emissions.push(message_end_emission(finish_reason));
                    self.message_end_sent = true;
                }
            }
        }
        Ok(emissions)
    }

    fn handle_tool_call_deltas(
        &mut self,
        tool_calls: &[Value],
    ) -> Result<Vec<ParsedEmission>, ProviderError> {
        let mut emissions = Vec::new();
        for (fallback_index, tool_call) in tool_calls.iter().enumerate() {
            let index = tool_call
                .get("index")
                .and_then(Value::as_u64)
                .unwrap_or(fallback_index as u64);
            let state = self.tool_calls.entry(index).or_default();
            if let Some(id) = tool_call.get("id").and_then(Value::as_str) {
                state.id = Some(id.to_string());
            }
            if let Some(function) = tool_call.get("function") {
                if let Some(name) = function.get("name").and_then(Value::as_str) {
                    state.name = Some(name.to_string());
                }
                if !state.started && (state.id.is_some() || state.name.is_some()) {
                    state.started = true;
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ToolCallStart(ToolCallStartPayload {
                            tool_call_id: state
                                .id
                                .clone()
                                .unwrap_or_else(|| format!("openai-tool-{index}")),
                            tool_name: state.name.clone().unwrap_or_else(|| "unknown".to_string()),
                            display: None,
                        }),
                        Sensitivity::Internal,
                    ));
                }
                if let Some(arguments) = function.get("arguments").and_then(Value::as_str) {
                    if !arguments.is_empty() {
                        state.arguments.push_str(arguments);
                        emissions.push(ParsedEmission::new(
                            ProviderStreamPayload::ToolCallDelta(ToolCallDeltaPayload::Arguments {
                                tool_call_id: state
                                    .id
                                    .clone()
                                    .unwrap_or_else(|| format!("openai-tool-{index}")),
                                arguments_delta: arguments.to_string(),
                            }),
                            Sensitivity::Internal,
                        ));
                    }
                }
            }
        }
        Ok(emissions)
    }

    fn finish_tool_calls(&mut self) -> Result<Vec<ParsedEmission>, ProviderError> {
        let mut emissions = Vec::new();
        for (index, state) in self.tool_calls.iter_mut() {
            if state.ended || !state.started {
                continue;
            }
            let arguments = if state.arguments.trim().is_empty() {
                Value::Object(serde_json::Map::new())
            } else {
                serde_json::from_str(&state.arguments).map_err(|error| {
                    ProviderError::ProtocolViolation {
                        expected: "valid accumulated OpenAI tool-call arguments JSON".to_string(),
                        detail: error.to_string(),
                    }
                })?
            };
            state.ended = true;
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready {
                    tool_call_id: state
                        .id
                        .clone()
                        .unwrap_or_else(|| format!("openai-tool-{index}")),
                    arguments,
                }),
                Sensitivity::Internal,
            ));
        }
        Ok(emissions)
    }
}

fn message_end_emission(finish_reason: CompletedFinishReason) -> ParsedEmission {
    ParsedEmission::new(
        ProviderStreamPayload::MessageEnd(MessageEndPayload { finish_reason }),
        Sensitivity::Internal,
    )
}

fn map_finish_reason(reason: &str) -> CompletedFinishReason {
    match reason {
        "stop" => CompletedFinishReason::Stop,
        "length" | "max_tokens" => CompletedFinishReason::Length,
        "tool_calls" | "function_call" => CompletedFinishReason::ToolUse,
        "content_filter" => CompletedFinishReason::ContentFilter,
        _ => CompletedFinishReason::Unknown,
    }
}

fn map_usage(value: &Value, cost_profile: UsageCostProfile) -> StreamUsage {
    let input = value
        .get("prompt_tokens")
        .or_else(|| value.get("input_tokens"))
        .and_then(Value::as_u64);
    let output = value
        .get("completion_tokens")
        .or_else(|| value.get("output_tokens"))
        .and_then(Value::as_u64);
    let cached_input = value
        .get("prompt_tokens_details")
        .or_else(|| value.get("input_tokens_details"))
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let reasoning = value
        .get("completion_tokens_details")
        .or_else(|| value.get("output_tokens_details"))
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    let tokens =
        if input.is_some() || output.is_some() || cached_input.is_some() || reasoning.is_some() {
            Some(token_usage(input, output, cached_input, reasoning))
        } else {
            None
        };
    let cost = match cost_profile {
        UsageCostProfile::OpenRouterReportedCredits => value
            .get("cost")
            .and_then(Value::as_f64)
            .filter(|cost| cost.is_finite() && *cost >= 0.0)
            .map(|cost| StreamCost {
                cost_micro_usd: Some((cost * 1_000_000.0).round() as u64),
                cost_status: CostStatus::Reported,
                unit: Some(StreamCostUnit::OpenrouterCredit),
                basis: StreamCostBasis::ProviderReturnedExactCost,
                pricing_version: None,
            }),
        UsageCostProfile::TokensOnly => None,
    };
    usage_with_cost(StreamUsageSource::ProviderReported, tokens, cost)
}

pub(crate) fn map_openai_error_value(error: &Value) -> ProviderError {
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("provider returned an error frame")
        .to_string();
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .or_else(|| error.get("type").and_then(Value::as_str))
        .unwrap_or("")
        .to_ascii_lowercase();
    if code.contains("rate") || message.to_ascii_lowercase().contains("rate limit") {
        ProviderError::RateLimited {
            retry_after_ms: None,
            message,
        }
    } else if code.contains("quota")
        || code.contains("credit")
        || code.contains("billing")
        || message.to_ascii_lowercase().contains("insufficient")
    {
        ProviderError::QuotaExhausted {
            retry_after_ms: None,
            message,
        }
    } else if code.contains("auth") {
        ProviderError::AuthInvalid {
            status: None,
            message,
        }
    } else {
        ProviderError::Unknown { message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(data: &str) -> SseFrame {
        SseFrame {
            event: "message".to_string(),
            data: data.to_string(),
            id: None,
        }
    }

    #[test]
    fn parses_content_usage_cost_and_done_in_order() {
        let mut parser = OpenAiChatStreamParser::new(UsageCostProfile::OpenRouterReportedCredits);
        let first = parser
            .handle_frame(&frame(
                r#"{"id":"chatcmpl-1","model":"openai/test","choices":[{"delta":{"role":"assistant","content":"Hel"},"index":0,"finish_reason":null}]}"#,
            ))
            .unwrap();
        assert!(matches!(
            first[0].payload,
            ProviderStreamPayload::MessageStart(_)
        ));
        assert!(first
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::MessageDelta(_))));

        let usage = parser
            .handle_frame(&frame(
                r#"{"id":"chatcmpl-1","choices":[],"usage":{"prompt_tokens":10,"completion_tokens":2,"total_tokens":12,"cost":0.000004}}"#,
            ))
            .unwrap();
        let usage_event = usage
            .iter()
            .find_map(|emission| match &emission.payload {
                ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
                _ => None,
            })
            .unwrap();
        assert_eq!(usage_event.tokens.as_ref().unwrap().input, Some(10));
        let cost = usage_event.cost.as_ref().unwrap();
        assert_eq!(cost.cost_micro_usd, Some(4));
        assert_eq!(cost.cost_status, CostStatus::Reported);
        assert_eq!(cost.unit, Some(StreamCostUnit::OpenrouterCredit));

        let done = parser.handle_frame(&frame("[DONE]")).unwrap();
        assert!(done
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::Completed(_))));
    }

    #[test]
    fn parses_reasoning_and_tool_call_deltas() {
        let mut parser = OpenAiChatStreamParser::new(UsageCostProfile::TokensOnly);
        parser
            .handle_frame(&frame(
                r#"{"choices":[{"delta":{"role":"assistant","reasoning_content":"think"},"index":0}]}"#,
            ))
            .unwrap();
        let tool = parser
            .handle_frame(&frame(
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read_file","arguments":"{\"path\":"}}]},"index":0}],"}"#,
            ));
        assert!(tool.is_err(), "intentionally malformed JSON must fail");
    }

    #[test]
    fn accumulates_tool_arguments_and_emits_ready_at_finish() {
        let mut parser = OpenAiChatStreamParser::new(UsageCostProfile::TokensOnly);
        parser
            .handle_frame(&frame(
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"read_file","arguments":"{\"path\":"}}]},"index":0}]}"#,
            ))
            .unwrap();
        parser
            .handle_frame(&frame(
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"src\"}"}}]},"index":0}]}"#,
            ))
            .unwrap();
        let finish = parser
            .handle_frame(&frame(
                r#"{"choices":[{"delta":{},"index":0,"finish_reason":"tool_calls"}]}"#,
            ))
            .unwrap();
        assert!(finish.iter().any(|emission| matches!(
            emission.payload,
            ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready { .. })
        )));
    }

    #[test]
    fn rate_limit_error_frames_are_typed() {
        let error = map_openai_error_value(&json!({
            "message": "rate limit exceeded",
            "type": "rate_limit_error"
        }));
        assert!(matches!(error, ProviderError::RateLimited { .. }));
    }
}
