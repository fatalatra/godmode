use crate::descriptor::{
    CapabilitySupport, CostModelDescriptor, HealthReport, ModelDescriptor, ModelInfoSource,
    OfferKind, ProtocolKind, ProviderAccountConfig, ProviderCapabilities, ProviderDescriptor,
};
use crate::emitter::{emit_cancellation, usage_with_cost, NormalizedStreamEmitter, ParsedEmission};
use crate::error::{ProviderError, TimeoutPhase};
use crate::http::{
    build_http_client, classify_error_response, endpoint_url, read_body_bounded_with_timeout,
    read_body_chunk_cancellation_aware, redact_text, send_request, validate_base_url, BodyRead,
    HttpClientConfig, SseFrame,
};
use crate::openai_compatible::{validate_additional_headers, SecretResolver};
use crate::{CompletionRequest, ModelProvider, ProviderStream};
use async_trait::async_trait;
use godmode_core::{CancellationHandle, MessageRole};
use godmode_types::{
    CompletedFinishReason, CostStatus, MessageEndPayload, ProviderHealthStatus,
    ProviderStreamPayload, ReasoningVisibility, Sensitivity, StreamCostBasis, StreamCostUnit,
    StreamMessageRole, StreamTokenUsage, StreamUsage, StreamUsageSource, ToolCallDeltaPayload,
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

pub const ANTHROPIC_BASE_URL: &str = "https://api.anthropic.com/v1";
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnthropicAuthScheme {
    ApiKey,
    Bearer,
}

#[derive(Clone)]
pub struct AnthropicConfig {
    pub account: ProviderAccountConfig,
    pub display_name: String,
    pub auth_scheme: AnthropicAuthScheme,
    pub anthropic_version: String,
    pub require_auth: bool,
    pub allow_insecure_http: bool,
    pub additional_headers: BTreeMap<String, String>,
    pub static_models: Vec<ModelDescriptor>,
    pub http: HttpClientConfig,
}

impl AnthropicConfig {
    pub fn anthropic(secret_ref: godmode_types::SecretReference, label: impl Into<String>) -> Self {
        Self {
            account: ProviderAccountConfig {
                account_id: godmode_types::ProviderAccountId::new(),
                provider_id: "anthropic".to_string(),
                label: label.into(),
                base_url: ANTHROPIC_BASE_URL.to_string(),
                secret_ref: Some(secret_ref),
            },
            display_name: "Anthropic Messages API".to_string(),
            auth_scheme: AnthropicAuthScheme::ApiKey,
            anthropic_version: ANTHROPIC_VERSION.to_string(),
            require_auth: true,
            allow_insecure_http: false,
            additional_headers: BTreeMap::new(),
            static_models: Vec::new(),
            http: HttpClientConfig::default(),
        }
    }
}

pub struct AnthropicProvider {
    descriptor: ProviderDescriptor,
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: AnthropicConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

impl AnthropicProvider {
    pub fn new(
        mut config: AnthropicConfig,
        resolver: Option<Arc<dyn SecretResolver>>,
    ) -> Result<Self, ProviderError> {
        validate_additional_headers(&config.additional_headers)?;
        let base_url = validate_base_url(&config.account.base_url, config.allow_insecure_http)?;
        let client = build_http_client(&config.http)?;
        let descriptor = ProviderDescriptor {
            provider_id: config.account.provider_id.clone(),
            family: "anthropic".to_string(),
            offer: "anthropic-messages-api".to_string(),
            profile: "messages".to_string(),
            kind: OfferKind::DirectModelApi,
            display_name: config.display_name.clone(),
            protocol: ProtocolKind::AnthropicMessages,
            capabilities: ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::yes(),
                reasoning: CapabilitySupport::ProviderDependent {
                    detail: Some("thinking configuration is model-generation dependent".to_string()),
                },
                cancellation: CapabilitySupport::partial(
                    "client aborts SSE; server-side cancellation is not a uniform guarantee",
                ),
                resume: CapabilitySupport::no("stateless Messages API; caller resends state"),
                usage: CapabilitySupport::yes(),
                cost: CapabilitySupport::partial(
                    "exact input/output/cache tokens are reported; dollar cost requires cache-aware pricebook estimation",
                ),
                rate_limit_visibility: CapabilitySupport::yes(),
                model_discovery: CapabilitySupport::yes(),
                structured_output: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on tool/structured-output feature availability".to_string()),
                },
                vision_input: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on model modality".to_string()),
                },
            },
            cost_model: CostModelDescriptor {
                basis: StreamCostBasis::ProviderTokensPlusPricebookEstimate,
                default_status: CostStatus::Estimated,
                unit: Some(StreamCostUnit::Usd),
                pricing_version: None,
                explanation: Some(
                    "Anthropic reports input, output, cache-read and cache-write tokens; cache-aware pricebook support is required for accurate dollars"
                        .to_string(),
                ),
            },
            endpoint_region_required: false,
            supports_offline: false,
            documentation_urls: vec![
                "https://platform.claude.com/docs/en/api/messages".to_string(),
                "https://platform.claude.com/docs/en/build-with-claude/streaming".to_string(),
            ],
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

    pub fn anthropic(
        secret_ref: godmode_types::SecretReference,
        resolver: Arc<dyn SecretResolver>,
    ) -> Result<Self, ProviderError> {
        Self::new(
            AnthropicConfig::anthropic(secret_ref, "Anthropic"),
            Some(resolver),
        )
    }

    async fn secret(&self) -> Result<Option<String>, ProviderError> {
        resolve_secret(
            &self.account,
            self.config.require_auth,
            self.resolver.as_ref(),
        )
        .await
    }

    fn apply_headers(
        &self,
        request: reqwest::RequestBuilder,
        secret: Option<&str>,
    ) -> reqwest::RequestBuilder {
        apply_anthropic_headers(request, secret, &self.config)
    }

    async fn fetch_models(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        let secret = self.secret().await?;
        let secret_material = secret.clone().into_iter().collect::<Vec<_>>();
        let response = send_request(
            self.apply_headers(
                self.client.get(endpoint_url(&self.base_url, "models")?),
                secret.as_deref(),
            ),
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
        let models: AnthropicModelsResponse =
            serde_json::from_str(&body).map_err(|error| ProviderError::ProtocolViolation {
                expected: "Anthropic /models JSON object".to_string(),
                detail: error.to_string(),
            })?;
        Ok(models
            .data
            .into_iter()
            .map(|model| model.into_descriptor(&self.account.provider_id))
            .collect())
    }

    fn stream_context(&self) -> AnthropicContext {
        AnthropicContext {
            account: self.account.clone(),
            base_url: self.base_url.clone(),
            client: self.client.clone(),
            config: self.config.clone(),
            resolver: self.resolver.clone(),
        }
    }
}

#[derive(Clone)]
struct AnthropicContext {
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: AnthropicConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

async fn resolve_secret(
    account: &ProviderAccountConfig,
    require_auth: bool,
    resolver: Option<&Arc<dyn SecretResolver>>,
) -> Result<Option<String>, ProviderError> {
    let Some(reference) = &account.secret_ref else {
        if require_auth {
            return Err(ProviderError::auth_missing());
        }
        return Ok(None);
    };
    let resolver = resolver.ok_or_else(|| ProviderError::SecretUnavailable {
        reference: reference.as_str().to_string(),
    })?;
    resolver.resolve_secret(reference).await.map(Some)
}

fn apply_anthropic_headers(
    mut request: reqwest::RequestBuilder,
    secret: Option<&str>,
    config: &AnthropicConfig,
) -> reqwest::RequestBuilder {
    if let Some(secret) = secret {
        request = match config.auth_scheme {
            AnthropicAuthScheme::ApiKey => request.header("x-api-key", secret),
            AnthropicAuthScheme::Bearer => request.bearer_auth(secret),
        };
    }
    request = request.header("anthropic-version", &config.anthropic_version);
    for (name, value) in &config.additional_headers {
        request = request.header(name, value);
    }
    request
}

#[async_trait]
impl ModelProvider for AnthropicProvider {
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
                message: Some("Anthropic /models probe succeeded".to_string()),
                remediation: None,
                model_count: Some(models.len() as u64),
                checked_at: chrono::Utc::now(),
            },
            Err(error) => health_error(error, started.elapsed().as_millis() as u64),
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
        let provider = self.stream_context();
        tokio::spawn(async move {
            let mut emitter = NormalizedStreamEmitter::new(
                tx,
                request.turn_id.to_string(),
                request.provider_session_id.to_string(),
                provider.account.provider_id.clone(),
                "anthropic-messages",
            );
            if !emitter
                .lifecycle_started(Some("Anthropic Messages stream started".to_string()))
                .await
            {
                return;
            }
            if let Err(error) =
                stream_messages(provider, request, cancel.clone(), &mut emitter).await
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

fn health_error(error: ProviderError, latency_ms: u64) -> HealthReport {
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
        latency_ms: Some(latency_ms),
        message: Some(error.to_string()),
        remediation: (status == ProviderHealthStatus::Unauthorized)
            .then(|| vec!["configure or replace the provider API key".to_string()]),
        model_count: None,
        checked_at: chrono::Utc::now(),
    }
}

async fn stream_messages(
    provider: AnthropicContext,
    request: CompletionRequest,
    cancel: CancellationHandle,
    emitter: &mut NormalizedStreamEmitter,
) -> Result<(), ProviderError> {
    let secret = resolve_secret(
        &provider.account,
        provider.config.require_auth,
        provider.resolver.as_ref(),
    )
    .await?;
    let secret_material = secret.clone().into_iter().collect::<Vec<_>>();
    let mut system = Vec::new();
    let mut messages = Vec::new();
    for message in &request.messages {
        match message.role {
            MessageRole::System => system.push(message.content.clone()),
            MessageRole::User | MessageRole::Tool => messages.push(json!({
                "role": "user",
                "content": [{"type":"text","text":message.content}],
            })),
            MessageRole::Assistant => messages.push(json!({
                "role": "assistant",
                "content": [{"type":"text","text":message.content}],
            })),
        }
    }
    let mut body = json!({
        "model": request.model.model_id,
        "messages": messages,
        "max_tokens": request.max_output_tokens.unwrap_or(1024),
        "stream": true,
    });
    if !system.is_empty() {
        body["system"] = json!(system.join("\n\n"));
    }
    if let Some(temperature) = request.temperature {
        body["temperature"] = json!(temperature);
    }

    let request_builder = apply_anthropic_headers(
        provider
            .client
            .post(endpoint_url(&provider.base_url, "messages")?)
            .json(&body),
        secret.as_deref(),
        &provider.config,
    );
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
    let mut parser = AnthropicStreamParser::default();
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
                    for emission in parser.handle_frame(&frame).map_err(|error| {
                        crate::http::redact_provider_error(error, &secret_material)
                    })? {
                        if !emitter.emit(emission.payload, emission.sensitivity).await {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
    decoder.finish()?;
    if !parser.completed {
        emitter
            .lifecycle_interrupted("Anthropic Messages SSE ended before message_stop")
            .await;
        return Err(ProviderError::StreamInterrupted {
            message: "Messages stream ended before message_stop".to_string(),
            partial_output_preserved: parser.partial_output_preserved(),
        });
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct AnthropicModelsResponse {
    #[serde(default)]
    data: Vec<AnthropicModel>,
}

#[derive(Debug, Deserialize)]
struct AnthropicModel {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(flatten)]
    additional: BTreeMap<String, Value>,
}

impl AnthropicModel {
    fn into_descriptor(self, provider: &str) -> ModelDescriptor {
        let mut descriptor = ModelDescriptor::new(
            provider,
            self.id.clone(),
            self.display_name.unwrap_or(self.id),
            ModelInfoSource::LiveApi,
        );
        descriptor.streaming = CapabilitySupport::yes();
        descriptor.tools = CapabilitySupport::yes();
        descriptor.reasoning = CapabilitySupport::ProviderDependent {
            detail: Some("thinking support is model-generation dependent".to_string()),
        };
        descriptor.extensions = self.additional.into_iter().collect();
        descriptor
    }
}

#[derive(Default)]
struct AnthropicBlockState {
    tool_call_id: Option<String>,
    tool_name: Option<String>,
    input_json: String,
    initial_input: Option<Value>,
    ended: bool,
}

#[derive(Default)]
struct AnthropicStreamParser {
    message_started: bool,
    message_end_sent: bool,
    completed: bool,
    saw_output: bool,
    finish_reason: Option<CompletedFinishReason>,
    last_usage: Option<StreamUsage>,
    blocks: BTreeMap<u64, AnthropicBlockState>,
}

impl AnthropicStreamParser {
    fn partial_output_preserved(&self) -> bool {
        self.saw_output
    }

    fn handle_frame(&mut self, frame: &SseFrame) -> Result<Vec<ParsedEmission>, ProviderError> {
        let data = frame.data.trim();
        if data.is_empty() {
            return Ok(Vec::new());
        }
        let value: Value =
            serde_json::from_str(data).map_err(|error| ProviderError::MalformedStream {
                detail: format!("invalid Anthropic SSE JSON frame: {error}"),
            })?;
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or(frame.event.as_str());
        let mut emissions = Vec::new();
        match event_type {
            "message_start" => {
                let message = value.get("message").unwrap_or(&value);
                self.start_message(message, &mut emissions);
                if let Some(usage) = message.get("usage") {
                    self.merge_usage(usage, &mut emissions);
                }
            }
            "content_block_start" => {
                self.start_message(&value, &mut emissions);
                let index = block_index(&value);
                if let Some(block) = value.get("content_block") {
                    if let Some("tool_use") = block.get("type").and_then(Value::as_str) {
                        let id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("anthropic-tool")
                            .to_string();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string();
                        let state = self.blocks.entry(index).or_default();
                        state.tool_call_id = Some(id.clone());
                        state.tool_name = Some(name.clone());
                        state.initial_input = block.get("input").cloned();
                        emissions.push(ParsedEmission::new(
                            ProviderStreamPayload::ToolCallStart(ToolCallStartPayload {
                                tool_call_id: id,
                                tool_name: name,
                                display: None,
                            }),
                            Sensitivity::Internal,
                        ));
                    }
                }
            }
            "content_block_delta" => {
                self.start_message(&value, &mut emissions);
                let index = block_index(&value);
                let Some(delta) = value.get("delta") else {
                    return Ok(emissions);
                };
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                self.saw_output = true;
                                emissions.push(ParsedEmission::new(
                                    ProviderStreamPayload::MessageDelta(
                                        godmode_types::MessageDeltaPayload {
                                            text: text.to_string(),
                                            channel: Some(godmode_types::StreamChannel::Assistant),
                                        },
                                    ),
                                    Sensitivity::Confidential,
                                ));
                            }
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                            if !text.is_empty() {
                                emissions.push(ParsedEmission::new(
                                    ProviderStreamPayload::ReasoningDelta(
                                        godmode_types::ReasoningDeltaPayload {
                                            text: text.to_string(),
                                            visibility: Some(ReasoningVisibility::Visible),
                                        },
                                    ),
                                    Sensitivity::Confidential,
                                ));
                            }
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str) {
                            if !partial.is_empty() {
                                let state = self.blocks.entry(index).or_default();
                                state.input_json.push_str(partial);
                                if let Some(tool_call_id) = state.tool_call_id.clone() {
                                    emissions.push(ParsedEmission::new(
                                        ProviderStreamPayload::ToolCallDelta(
                                            ToolCallDeltaPayload::Arguments {
                                                tool_call_id,
                                                arguments_delta: partial.to_string(),
                                            },
                                        ),
                                        Sensitivity::Internal,
                                    ));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                emissions.extend(self.finish_block(block_index(&value))?);
            }
            "message_delta" => {
                if let Some(stop_reason) = value
                    .get("delta")
                    .and_then(|delta| delta.get("stop_reason"))
                    .and_then(Value::as_str)
                {
                    self.finish_reason = Some(map_anthropic_finish_reason(stop_reason));
                }
                if let Some(usage) = value.get("usage") {
                    self.merge_usage(usage, &mut emissions);
                }
            }
            "message_stop" => {
                self.completed = true;
                emissions.extend(self.finish_all_blocks()?);
                let finish_reason = self.finish_reason.unwrap_or(CompletedFinishReason::Unknown);
                if !self.message_end_sent {
                    self.message_end_sent = true;
                    emissions.push(message_end_emission(finish_reason));
                }
                emissions.push(ParsedEmission::new(
                    ProviderStreamPayload::Completed(godmode_types::CompletedPayload {
                        finish_reason,
                        usage: self.last_usage.clone(),
                    }),
                    Sensitivity::Internal,
                ));
            }
            "error" => return Err(map_anthropic_error_value(&value)),
            "ping" => {}
            _ => {}
        }
        Ok(emissions)
    }

    fn start_message(&mut self, value: &Value, emissions: &mut Vec<ParsedEmission>) {
        if self.message_started {
            return;
        }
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

    fn merge_usage(&mut self, update: &Value, emissions: &mut Vec<ParsedEmission>) {
        let prior_tokens = self
            .last_usage
            .as_ref()
            .and_then(|usage| usage.tokens.clone())
            .unwrap_or_default();
        let cached_input = update
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .or(prior_tokens.cached_input);
        let cache_write = update
            .get("cache_creation_input_tokens")
            .and_then(Value::as_u64)
            .or(prior_tokens.cache_write);
        let input = update
            .get("input_tokens")
            .and_then(Value::as_u64)
            .map(|input| {
                input
                    .saturating_add(
                        update
                            .get("cache_read_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    )
                    .saturating_add(
                        update
                            .get("cache_creation_input_tokens")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                    )
            })
            .or(prior_tokens.input);
        let output = update
            .get("output_tokens")
            .and_then(Value::as_u64)
            .or(prior_tokens.output);
        let reasoning_output = update
            .get("output_tokens_details")
            .and_then(|details| details.get("thinking_tokens"))
            .and_then(Value::as_u64)
            .or(prior_tokens.reasoning_output);
        let tokens = StreamTokenUsage {
            input,
            output,
            total: match (input, output) {
                (Some(input), Some(output)) => Some(input.saturating_add(output)),
                (input, None) => input,
                (None, output) => output,
            },
            cached_input,
            cache_write,
            reasoning_output,
        };
        let usage = usage_with_cost(StreamUsageSource::ProviderReported, Some(tokens), None);
        self.last_usage = Some(usage.clone());
        emissions.push(ParsedEmission::new(
            ProviderStreamPayload::UsageUpdate(godmode_types::UsageUpdatePayload { usage }),
            Sensitivity::Internal,
        ));
    }

    fn finish_block(&mut self, index: u64) -> Result<Vec<ParsedEmission>, ProviderError> {
        let Some(state) = self.blocks.get_mut(&index) else {
            return Ok(Vec::new());
        };
        if state.ended {
            return Ok(Vec::new());
        }
        state.ended = true;
        let Some(tool_call_id) = state.tool_call_id.clone() else {
            return Ok(Vec::new());
        };
        let arguments = if state.input_json.trim().is_empty() {
            state
                .initial_input
                .clone()
                .unwrap_or(Value::Object(serde_json::Map::new()))
        } else {
            serde_json::from_str(&state.input_json).map_err(|error| {
                ProviderError::ProtocolViolation {
                    expected: "valid accumulated Anthropic tool_use input JSON".to_string(),
                    detail: error.to_string(),
                }
            })?
        };
        Ok(vec![ParsedEmission::new(
            ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready {
                tool_call_id,
                arguments,
            }),
            Sensitivity::Internal,
        )])
    }

    fn finish_all_blocks(&mut self) -> Result<Vec<ParsedEmission>, ProviderError> {
        let indexes = self.blocks.keys().copied().collect::<Vec<_>>();
        let mut emissions = Vec::new();
        for index in indexes {
            emissions.extend(self.finish_block(index)?);
        }
        Ok(emissions)
    }
}

fn block_index(value: &Value) -> u64 {
    value.get("index").and_then(Value::as_u64).unwrap_or(0)
}

fn map_anthropic_finish_reason(reason: &str) -> CompletedFinishReason {
    match reason {
        "end_turn" | "stop_sequence" => CompletedFinishReason::Stop,
        "max_tokens" => CompletedFinishReason::Length,
        "tool_use" => CompletedFinishReason::ToolUse,
        "refusal" => CompletedFinishReason::ContentFilter,
        _ => CompletedFinishReason::Unknown,
    }
}

fn map_anthropic_error_value(value: &Value) -> ProviderError {
    let error = value.get("error").unwrap_or(value);
    let error_type = error
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown_error");
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("Anthropic stream error")
        .to_string();
    match error_type {
        "authentication_error" => ProviderError::AuthInvalid {
            status: None,
            message,
        },
        "permission_error" => ProviderError::PermissionDenied { message },
        "rate_limit_error" => ProviderError::RateLimited {
            retry_after_ms: None,
            message,
        },
        "overloaded_error" => ProviderError::ProviderOverloaded {
            retryable: true,
            message,
        },
        "invalid_request_error" | "request_too_large" => ProviderError::ProtocolViolation {
            expected: "valid Anthropic Messages request".to_string(),
            detail: message,
        },
        _ => ProviderError::Unknown { message },
    }
}

fn message_end_emission(finish_reason: CompletedFinishReason) -> ParsedEmission {
    ParsedEmission::new(
        ProviderStreamPayload::MessageEnd(MessageEndPayload { finish_reason }),
        Sensitivity::Internal,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(event: &str, data: &str) -> SseFrame {
        SseFrame {
            event: event.to_string(),
            data: data.to_string(),
            id: None,
        }
    }

    #[test]
    fn parses_cache_usage_and_completion() {
        let mut parser = AnthropicStreamParser::default();
        let first = parser
            .handle_frame(&frame(
                "message_start",
                r#"{"type":"message_start","message":{"model":"claude-test","usage":{"input_tokens":20,"cache_read_input_tokens":7,"cache_creation_input_tokens":5,"output_tokens":1}}}"#,
            ))
            .unwrap();
        let usage = first
            .iter()
            .find_map(|emission| match &emission.payload {
                ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
                _ => None,
            })
            .unwrap();
        let tokens = usage.tokens.as_ref().unwrap();
        assert_eq!(tokens.input, Some(32));
        assert_eq!(tokens.cached_input, Some(7));
        assert_eq!(tokens.cache_write, Some(5));
        parser
            .handle_frame(&frame(
                "message_delta",
                r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":9}}"#,
            ))
            .unwrap();
        let stop = parser
            .handle_frame(&frame("message_stop", r#"{"type":"message_stop"}"#))
            .unwrap();
        assert!(stop.iter().any(|emission| matches!(
            &emission.payload,
            ProviderStreamPayload::Completed(payload)
                if payload.finish_reason == CompletedFinishReason::Stop
                    && payload.usage.as_ref().and_then(|usage| usage.tokens.as_ref()).and_then(|tokens| tokens.output) == Some(9)
        )));
    }

    #[test]
    fn maps_tool_use_input_json_lifecycle() {
        let mut parser = AnthropicStreamParser::default();
        assert!(parser
            .handle_frame(&frame(
                "content_block_start",
                r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup","input":{}}}"#,
            ))
            .unwrap()
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::ToolCallStart(_))));
        parser
            .handle_frame(&frame(
                "content_block_delta",
                r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Paris\"}"}}"#,
            ))
            .unwrap();
        let end = parser
            .handle_frame(&frame(
                "content_block_stop",
                r#"{"type":"content_block_stop","index":1}"#,
            ))
            .unwrap();
        assert!(end.iter().any(|emission| matches!(
            &emission.payload,
            ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready { tool_call_id, arguments })
                if tool_call_id == "toolu_1" && arguments["city"] == "Paris"
        )));
    }

    #[test]
    fn maps_thinking_delta_to_reasoning() {
        let mut parser = AnthropicStreamParser::default();
        let events = parser
            .handle_frame(&frame(
                "content_block_delta",
                r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"thinking"}}"#,
            ))
            .unwrap();
        assert!(events.iter().any(|emission| matches!(
            &emission.payload,
            ProviderStreamPayload::ReasoningDelta(payload)
                if payload.text == "thinking" && payload.visibility == Some(ReasoningVisibility::Visible)
        )));
    }
}
