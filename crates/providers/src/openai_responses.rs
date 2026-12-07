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
use crate::openai_compatible::{
    map_openai_error_value, validate_additional_headers, SecretResolver,
};
use crate::{CompletionRequest, ModelProvider, ProviderStream};
use async_trait::async_trait;
use godmode_core::CancellationHandle;
use godmode_types::{
    CompletedFinishReason, CostStatus, MessageEndPayload, ProviderHealthStatus,
    ProviderStreamPayload, Sensitivity, StreamCostBasis, StreamCostUnit, StreamMessageRole,
    StreamUsage, StreamUsageSource, ToolCallDeltaPayload, ToolCallEndPayload, ToolCallStartPayload,
};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

pub const OPENAI_RESPONSES_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Clone)]
pub struct OpenAiResponsesConfig {
    pub account: ProviderAccountConfig,
    pub display_name: String,
    pub require_auth: bool,
    pub allow_insecure_http: bool,
    pub additional_headers: BTreeMap<String, String>,
    pub static_models: Vec<ModelDescriptor>,
    pub http: HttpClientConfig,
}

impl OpenAiResponsesConfig {
    pub fn openai(secret_ref: godmode_types::SecretReference, label: impl Into<String>) -> Self {
        Self {
            account: ProviderAccountConfig {
                account_id: godmode_types::ProviderAccountId::new(),
                provider_id: "openai".to_string(),
                label: label.into(),
                base_url: OPENAI_RESPONSES_BASE_URL.to_string(),
                secret_ref: Some(secret_ref),
            },
            display_name: "OpenAI Responses API".to_string(),
            require_auth: true,
            allow_insecure_http: false,
            additional_headers: BTreeMap::new(),
            static_models: Vec::new(),
            http: HttpClientConfig::default(),
        }
    }
}

pub struct OpenAiResponsesProvider {
    descriptor: ProviderDescriptor,
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: OpenAiResponsesConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

impl OpenAiResponsesProvider {
    pub fn new(
        mut config: OpenAiResponsesConfig,
        resolver: Option<Arc<dyn SecretResolver>>,
    ) -> Result<Self, ProviderError> {
        validate_additional_headers(&config.additional_headers)?;
        let base_url = validate_base_url(&config.account.base_url, config.allow_insecure_http)?;
        let client = build_http_client(&config.http)?;
        let descriptor = ProviderDescriptor {
            provider_id: config.account.provider_id.clone(),
            family: "openai".to_string(),
            offer: "openai-responses-api".to_string(),
            profile: "responses".to_string(),
            kind: OfferKind::DirectModelApi,
            display_name: config.display_name.clone(),
            protocol: ProtocolKind::OpenAiResponses,
            capabilities: ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::yes(),
                reasoning: CapabilitySupport::ProviderDependent {
                    detail: Some("reasoning items and effort are model dependent".to_string()),
                },
                cancellation: CapabilitySupport::partial(
                    "client aborts SSE; authoritative cancel endpoint requires background responses",
                ),
                resume: CapabilitySupport::partial(
                    "responses can chain with previous_response_id; not a coding-agent session",
                ),
                usage: CapabilitySupport::yes(),
                cost: CapabilitySupport::partial(
                    "tokens are provider-reported; dollars require pricebook estimation",
                ),
                rate_limit_visibility: CapabilitySupport::yes(),
                model_discovery: CapabilitySupport::yes(),
                structured_output: CapabilitySupport::ProviderDependent {
                    detail: Some("depends on model and response format support".to_string()),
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
                    "OpenAI Responses returns token usage; monetary cost requires a versioned pricebook"
                        .to_string(),
                ),
            },
            endpoint_region_required: false,
            supports_offline: false,
            documentation_urls: vec![
                "https://developers.openai.com/api/reference/responses/overview".to_string(),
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

    pub fn openai(
        secret_ref: godmode_types::SecretReference,
        resolver: Arc<dyn SecretResolver>,
    ) -> Result<Self, ProviderError> {
        Self::new(
            OpenAiResponsesConfig::openai(secret_ref, "OpenAI"),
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

    fn apply_headers(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&str>,
    ) -> reqwest::RequestBuilder {
        if let Some(secret) = bearer {
            request = request.bearer_auth(secret);
        }
        for (name, value) in &self.config.additional_headers {
            request = request.header(name, value);
        }
        request
    }

    async fn fetch_models(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        let bearer = self.bearer_secret().await?;
        let secret_material = bearer.clone().into_iter().collect::<Vec<_>>();
        let response = send_request(
            self.apply_headers(
                self.client.get(endpoint_url(&self.base_url, "models")?),
                bearer.as_deref(),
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
        let models: OpenAiModelsResponse =
            serde_json::from_str(&body).map_err(|error| ProviderError::ProtocolViolation {
                expected: "OpenAI /models JSON object".to_string(),
                detail: error.to_string(),
            })?;
        Ok(models
            .data
            .into_iter()
            .map(|model| model.into_descriptor(&self.account.provider_id))
            .collect())
    }

    fn stream_context(&self) -> OpenAiResponsesContext {
        OpenAiResponsesContext {
            account: self.account.clone(),
            base_url: self.base_url.clone(),
            client: self.client.clone(),
            config: self.config.clone(),
            resolver: self.resolver.clone(),
        }
    }
}

struct OpenAiResponsesContext {
    account: ProviderAccountConfig,
    base_url: Url,
    client: reqwest::Client,
    config: OpenAiResponsesConfig,
    resolver: Option<Arc<dyn SecretResolver>>,
}

impl OpenAiResponsesContext {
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

    fn apply_headers(
        &self,
        mut request: reqwest::RequestBuilder,
        bearer: Option<&str>,
    ) -> reqwest::RequestBuilder {
        if let Some(secret) = bearer {
            request = request.bearer_auth(secret);
        }
        for (name, value) in &self.config.additional_headers {
            request = request.header(name, value);
        }
        request
    }
}

#[async_trait]
impl ModelProvider for OpenAiResponsesProvider {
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
                message: Some("OpenAI /models probe succeeded".to_string()),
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
                "openai-responses",
            );
            if !emitter
                .lifecycle_started(Some("OpenAI Responses stream started".to_string()))
                .await
            {
                return;
            }
            if let Err(error) =
                stream_responses(provider, request, cancel.clone(), &mut emitter).await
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

async fn stream_responses(
    provider: OpenAiResponsesContext,
    request: CompletionRequest,
    cancel: CancellationHandle,
    emitter: &mut NormalizedStreamEmitter,
) -> Result<(), ProviderError> {
    let bearer = provider.bearer_secret().await?;
    let secret_material = bearer.clone().into_iter().collect::<Vec<_>>();
    let input = request
        .messages
        .iter()
        .map(|message| {
            json!({
                "type": "message",
                "role": match message.role {
                    godmode_core::MessageRole::System => "system",
                    godmode_core::MessageRole::User => "user",
                    godmode_core::MessageRole::Assistant => "assistant",
                    godmode_core::MessageRole::Tool => "user",
                },
                "content": [{
                    "type": if matches!(message.role, godmode_core::MessageRole::Assistant) { "output_text" } else { "input_text" },
                    "text": message.content
                }],
            })
        })
        .collect::<Vec<_>>();
    let mut body = json!({
        "model": request.model.model_id,
        "input": input,
        "stream": true,
    });
    if let Some(max_output_tokens) = request.max_output_tokens {
        body["max_output_tokens"] = json!(max_output_tokens);
    }
    if let Some(temperature) = request.temperature {
        body["temperature"] = json!(temperature);
    }

    let request_builder = provider.apply_headers(
        provider
            .client
            .post(endpoint_url(&provider.base_url, "responses")?)
            .json(&body),
        bearer.as_deref(),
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
    let mut parser = ResponsesStreamParser::default();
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
            .lifecycle_interrupted("OpenAI Responses SSE ended before response.completed")
            .await;
        return Err(ProviderError::StreamInterrupted {
            message: "Responses stream ended before response.completed".to_string(),
            partial_output_preserved: parser.partial_output_preserved(),
        });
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
    #[serde(flatten)]
    additional: BTreeMap<String, Value>,
}

impl OpenAiModel {
    fn into_descriptor(self, provider: &str) -> ModelDescriptor {
        let mut descriptor =
            ModelDescriptor::new(provider, self.id.clone(), self.id, ModelInfoSource::LiveApi);
        descriptor.streaming = CapabilitySupport::yes();
        descriptor.tools = CapabilitySupport::ProviderDependent {
            detail: Some("tool support is model dependent".to_string()),
        };
        descriptor.reasoning = CapabilitySupport::ProviderDependent {
            detail: Some("reasoning support is model dependent".to_string()),
        };
        descriptor.extensions = self.additional.into_iter().collect();
        descriptor
    }
}

#[derive(Default)]
struct ResponsesToolState {
    id: String,
    name: String,
    arguments: String,
    started: bool,
    ended: bool,
}

#[derive(Default)]
struct ResponsesStreamParser {
    message_started: bool,
    message_end_sent: bool,
    completed: bool,
    saw_output: bool,
    last_usage: Option<StreamUsage>,
    tool_calls: BTreeMap<String, ResponsesToolState>,
}

impl ResponsesStreamParser {
    fn partial_output_preserved(&self) -> bool {
        self.saw_output
    }

    fn handle_frame(&mut self, frame: &SseFrame) -> Result<Vec<ParsedEmission>, ProviderError> {
        let data = frame.data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(Vec::new());
        }
        let value: Value =
            serde_json::from_str(data).map_err(|error| ProviderError::MalformedStream {
                detail: format!("invalid OpenAI Responses SSE JSON frame: {error}"),
            })?;
        if let Some(error) = value.get("error") {
            return Err(map_openai_error_value(error));
        }
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or(frame.event.as_str());
        let mut emissions = Vec::new();
        match event_type {
            "response.created" | "response.in_progress" => {
                self.start_message(value.get("response").unwrap_or(&value), &mut emissions);
            }
            "response.output_text.delta" => {
                self.start_message(&value, &mut emissions);
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    if !delta.is_empty() {
                        self.saw_output = true;
                        emissions.push(ParsedEmission::new(
                            ProviderStreamPayload::MessageDelta(
                                godmode_types::MessageDeltaPayload {
                                    text: delta.to_string(),
                                    channel: Some(godmode_types::StreamChannel::Assistant),
                                },
                            ),
                            Sensitivity::Confidential,
                        ));
                    }
                }
            }
            "response.output_item.added" => {
                if let Some(item) = value.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        emissions.extend(self.start_tool_call(item)?);
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let key = tool_key(&value);
                let delta = value.get("delta").and_then(Value::as_str).unwrap_or("");
                if !delta.is_empty() {
                    let state =
                        self.tool_calls
                            .entry(key.clone())
                            .or_insert_with(|| ResponsesToolState {
                                id: key.clone(),
                                name: "unknown".to_string(),
                                arguments: String::new(),
                                started: false,
                                ended: false,
                            });
                    state.arguments.push_str(delta);
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ToolCallDelta(ToolCallDeltaPayload::Arguments {
                            tool_call_id: state.id.clone(),
                            arguments_delta: delta.to_string(),
                        }),
                        Sensitivity::Internal,
                    ));
                }
            }
            "response.function_call_arguments.done" => {
                if let Some(arguments) = value.get("arguments").and_then(Value::as_str) {
                    let key = tool_key(&value);
                    if let Some(state) = self.tool_calls.get_mut(&key) {
                        state.arguments = arguments.to_string();
                    }
                }
                emissions.extend(self.finish_tool_call(&tool_key(&value))?);
            }
            "response.output_item.done" => {
                if let Some(item) = value.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("function_call") {
                        let key = item
                            .get("id")
                            .and_then(Value::as_str)
                            .map(ToOwned::to_owned)
                            .unwrap_or_else(|| tool_key(&value));
                        if let Some(arguments) = item.get("arguments").and_then(Value::as_str) {
                            if let Some(state) = self.tool_calls.get_mut(&key) {
                                if state.arguments.is_empty() {
                                    state.arguments = arguments.to_string();
                                }
                            }
                        }
                        emissions.extend(self.finish_tool_call(&key)?);
                    }
                }
            }
            "response.completed" => {
                self.completed = true;
                let response = value.get("response").unwrap_or(&value);
                self.start_message(response, &mut emissions);
                if let Some(usage) = response.get("usage") {
                    let usage = map_responses_usage(usage);
                    self.last_usage = Some(usage.clone());
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::UsageUpdate(godmode_types::UsageUpdatePayload {
                            usage,
                        }),
                        Sensitivity::Internal,
                    ));
                }
                emissions.extend(self.finish_all_tool_calls()?);
                if !self.message_end_sent {
                    self.message_end_sent = true;
                    emissions.push(message_end_emission(CompletedFinishReason::Stop));
                }
                emissions.push(ParsedEmission::new(
                    ProviderStreamPayload::Completed(godmode_types::CompletedPayload {
                        finish_reason: CompletedFinishReason::Stop,
                        usage: self.last_usage.clone(),
                    }),
                    Sensitivity::Internal,
                ));
            }
            "response.failed" => {
                let response = value.get("response").unwrap_or(&value);
                if let Some(error) = response.get("error") {
                    return Err(map_openai_error_value(error));
                }
                return Err(ProviderError::Unknown {
                    message: "OpenAI Responses stream failed without an error object".to_string(),
                });
            }
            "response.incomplete" => {
                self.completed = true;
                let response = value.get("response").unwrap_or(&value);
                self.start_message(response, &mut emissions);
                if let Some(usage) = response.get("usage") {
                    let usage = map_responses_usage(usage);
                    self.last_usage = Some(usage.clone());
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::UsageUpdate(godmode_types::UsageUpdatePayload {
                            usage,
                        }),
                        Sensitivity::Internal,
                    ));
                }
                emissions.extend(self.finish_all_tool_calls()?);
                let reason = response
                    .get("incomplete_details")
                    .and_then(|details| details.get("reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let finish_reason = match reason {
                    "max_output_tokens" | "max_tokens" => CompletedFinishReason::Length,
                    "content_filter" => CompletedFinishReason::ContentFilter,
                    _ => CompletedFinishReason::Unknown,
                };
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
            _ if event_type.starts_with("response.reasoning") && event_type.ends_with(".delta") => {
                self.start_message(&value, &mut emissions);
                let text = value
                    .get("delta")
                    .and_then(Value::as_str)
                    .or_else(|| value.get("text").and_then(Value::as_str))
                    .unwrap_or("");
                if !text.is_empty() {
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ReasoningDelta(
                            godmode_types::ReasoningDeltaPayload {
                                text: text.to_string(),
                                visibility: None,
                            },
                        ),
                        Sensitivity::Confidential,
                    ));
                }
            }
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

    fn start_tool_call(&mut self, item: &Value) -> Result<Vec<ParsedEmission>, ProviderError> {
        let item_key = item
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| item.get("call_id").and_then(Value::as_str))
            .unwrap_or("openai-response-tool")
            .to_string();
        let id = item
            .get("call_id")
            .and_then(Value::as_str)
            .or_else(|| item.get("id").and_then(Value::as_str))
            .unwrap_or("openai-response-tool")
            .to_string();
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let state = self
            .tool_calls
            .entry(item_key)
            .or_insert_with(|| ResponsesToolState {
                id: id.clone(),
                name: name.clone(),
                arguments: String::new(),
                started: false,
                ended: false,
            });
        state.name = name.clone();
        if state.started {
            return Ok(Vec::new());
        }
        state.started = true;
        Ok(vec![ParsedEmission::new(
            ProviderStreamPayload::ToolCallStart(ToolCallStartPayload {
                tool_call_id: id,
                tool_name: name,
                display: None,
            }),
            Sensitivity::Internal,
        )])
    }

    fn finish_tool_call(&mut self, key: &str) -> Result<Vec<ParsedEmission>, ProviderError> {
        let Some(state) = self.tool_calls.get_mut(key) else {
            return Ok(Vec::new());
        };
        if state.ended || !state.started {
            return Ok(Vec::new());
        }
        let arguments = parse_tool_arguments(&state.arguments, "OpenAI Responses")?;
        state.ended = true;
        Ok(vec![ParsedEmission::new(
            ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready {
                tool_call_id: state.id.clone(),
                arguments,
            }),
            Sensitivity::Internal,
        )])
    }

    fn finish_all_tool_calls(&mut self) -> Result<Vec<ParsedEmission>, ProviderError> {
        let keys = self.tool_calls.keys().cloned().collect::<Vec<_>>();
        let mut emissions = Vec::new();
        for key in keys {
            emissions.extend(self.finish_tool_call(&key)?);
        }
        Ok(emissions)
    }
}

fn tool_key(value: &Value) -> String {
    value
        .get("item_id")
        .and_then(Value::as_str)
        .or_else(|| value.get("call_id").and_then(Value::as_str))
        .or_else(|| value.get("id").and_then(Value::as_str))
        .unwrap_or("openai-response-tool")
        .to_string()
}

fn parse_tool_arguments(arguments: &str, provider: &str) -> Result<Value, ProviderError> {
    if arguments.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_str(arguments).map_err(|error| ProviderError::ProtocolViolation {
        expected: format!("valid accumulated {provider} tool-call arguments JSON"),
        detail: error.to_string(),
    })
}

fn message_end_emission(finish_reason: CompletedFinishReason) -> ParsedEmission {
    ParsedEmission::new(
        ProviderStreamPayload::MessageEnd(MessageEndPayload { finish_reason }),
        Sensitivity::Internal,
    )
}

fn map_responses_usage(value: &Value) -> StreamUsage {
    let input = value.get("input_tokens").and_then(Value::as_u64);
    let output = value.get("output_tokens").and_then(Value::as_u64);
    let cached_input = value
        .get("input_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let reasoning = value
        .get("output_tokens_details")
        .and_then(|details| details.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    let tokens =
        if input.is_some() || output.is_some() || cached_input.is_some() || reasoning.is_some() {
            Some(token_usage(input, output, cached_input, reasoning))
        } else {
            None
        };
    usage_with_cost(StreamUsageSource::ProviderReported, tokens, None)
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
    fn parses_text_reasoning_usage_and_completion() {
        let mut parser = ResponsesStreamParser::default();
        assert!(parser
            .handle_frame(&frame(
                "response.created",
                r#"{"type":"response.created","response":{"model":"gpt-test"}}"#,
            ))
            .unwrap()
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::MessageStart(_))));
        assert!(parser
            .handle_frame(&frame(
                "response.reasoning_text.delta",
                r#"{"type":"response.reasoning_text.delta","delta":"think"}"#,
            ))
            .unwrap()
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::ReasoningDelta(_))));
        assert!(parser
            .handle_frame(&frame(
                "response.output_text.delta",
                r#"{"type":"response.output_text.delta","delta":"hello"}"#,
            ))
            .unwrap()
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::MessageDelta(_))));
        let final_events = parser
            .handle_frame(&frame(
                "response.completed",
                r#"{"type":"response.completed","response":{"model":"gpt-test","usage":{"input_tokens":10,"output_tokens":4,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":2}}}}"#,
            ))
            .unwrap();
        let usage = final_events
            .iter()
            .find_map(|emission| match &emission.payload {
                ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
                _ => None,
            })
            .unwrap();
        let tokens = usage.tokens.as_ref().unwrap();
        assert_eq!(tokens.input, Some(10));
        assert_eq!(tokens.output, Some(4));
        assert_eq!(tokens.cached_input, Some(3));
        assert_eq!(tokens.reasoning_output, Some(2));
        assert!(final_events
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::Completed(_))));
    }

    #[test]
    fn accumulates_function_call_arguments() {
        let mut parser = ResponsesStreamParser::default();
        parser
            .handle_frame(&frame(
                "response.output_item.added",
                r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc1","call_id":"call1","name":"lookup","arguments":""}}"#,
            ))
            .unwrap();
        parser
            .handle_frame(&frame(
                "response.function_call_arguments.delta",
                r#"{"type":"response.function_call_arguments.delta","item_id":"fc1","delta":"{\"city\":"}"#,
            ))
            .unwrap();
        let events = parser
            .handle_frame(&frame(
                "response.function_call_arguments.done",
                r#"{"type":"response.function_call_arguments.done","item_id":"fc1","arguments":"{\"city\":\"Paris\"}"}"#,
            ))
            .unwrap();
        assert!(
            events.iter().any(|emission| matches!(
                &emission.payload,
                ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready { tool_call_id, arguments })
                    if tool_call_id == "call1" && arguments["city"] == "Paris"
            )),
            "unexpected events: {events:?}"
        );
    }

    #[test]
    fn malformed_frame_is_typed() {
        let mut parser = ResponsesStreamParser::default();
        assert!(matches!(
            parser.handle_frame(&frame("response.output_text.delta", "{bad")),
            Err(ProviderError::MalformedStream { .. })
        ));
    }
}
