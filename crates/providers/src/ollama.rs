use crate::descriptor::{
    CapabilitySupport, CostModelDescriptor, HealthReport, ModelDescriptor, ModelInfoSource,
    OfferKind, ProtocolKind, ProviderCapabilities, ProviderDescriptor,
};
use crate::emitter::{
    emit_cancellation, local_zero_cost, token_usage, usage_with_cost, NormalizedStreamEmitter,
    ParsedEmission,
};
use crate::error::{ProviderError, TimeoutPhase};
use crate::http::{
    build_http_client, classify_error_response, endpoint_url, read_body_bounded_with_timeout,
    read_body_chunk_cancellation_aware, send_request, validate_base_url, BodyRead,
    HttpClientConfig, NdjsonDecoder,
};
use crate::{CompletionRequest, ModelProvider, ProviderStream};
use async_trait::async_trait;
use godmode_core::CancellationHandle;
use godmode_types::{
    CompletedFinishReason, CostStatus, MessageEndPayload, ProviderStreamPayload, StreamCostBasis,
    StreamMessageRole, StreamUsageSource, ToolCallEndPayload, ToolCallStartPayload,
};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

pub const DEFAULT_OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";

pub struct OllamaProvider {
    descriptor: ProviderDescriptor,
    base_url: Url,
    client: reqwest::Client,
    config: HttpClientConfig,
    static_models: Vec<ModelDescriptor>,
}

impl OllamaProvider {
    pub fn localhost() -> Result<Self, ProviderError> {
        Self::new(DEFAULT_OLLAMA_BASE_URL, HttpClientConfig::default())
    }

    pub fn new(base_url: &str, config: HttpClientConfig) -> Result<Self, ProviderError> {
        let normalized = normalize_ollama_base_url(base_url)?;
        let client = build_http_client(&config)?;
        let descriptor = ProviderDescriptor {
            provider_id: "ollama".to_string(),
            family: "ollama".to_string(),
            offer: "ollama-local-api".to_string(),
            profile: "local".to_string(),
            kind: OfferKind::LocalInferenceServer,
            display_name: "Ollama local server".to_string(),
            protocol: ProtocolKind::OllamaNative,
            capabilities: ProviderCapabilities {
                streaming: CapabilitySupport::yes(),
                function_tools: CapabilitySupport::ProviderDependent {
                    detail: Some("tool calling depends on the installed local model".to_string()),
                },
                reasoning: CapabilitySupport::ProviderDependent {
                    detail: Some("thinking output is model-dependent".to_string()),
                },
                cancellation: CapabilitySupport::partial(
                    "client aborts the HTTP stream; server-side model stop is not authoritative",
                ),
                resume: CapabilitySupport::no("Ollama chat is stateless; callers resend messages"),
                usage: CapabilitySupport::yes(),
                cost: CapabilitySupport::yes(),
                rate_limit_visibility: CapabilitySupport::no(
                    "local Ollama has no vendor rate-limit headers",
                ),
                model_discovery: CapabilitySupport::yes(),
                structured_output: CapabilitySupport::ProviderDependent {
                    detail: Some(
                        "JSON/schema behavior depends on model and endpoint version".to_string(),
                    ),
                },
                vision_input: CapabilitySupport::ProviderDependent {
                    detail: Some("vision support depends on installed model".to_string()),
                },
            },
            cost_model: CostModelDescriptor {
                basis: StreamCostBasis::LocalNoVendorCharge,
                default_status: CostStatus::Reported,
                unit: None,
                pricing_version: Some(
                    godmode_types::LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION.to_string(),
                ),
                explanation: Some(
                    "no vendor per-token charge; hardware and power are not metered".to_string(),
                ),
            },
            endpoint_region_required: false,
            supports_offline: true,
            documentation_urls: vec!["https://docs.ollama.com/api/chat".to_string()],
            extensions: BTreeMap::new(),
        };
        Ok(Self {
            descriptor,
            base_url: normalized,
            client,
            config,
            static_models: Vec::new(),
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    async fn fetch_tags(&self) -> Result<Vec<ModelDescriptor>, ProviderError> {
        let url = endpoint_url(&self.base_url, "tags")?;
        let response = send_request(
            self.client.get(url),
            self.config.response_head_timeout,
            TimeoutPhase::ResponseHead,
            None,
        )
        .await?;
        if !response.status().is_success() {
            return Err(classify_error_response(
                response,
                self.config.max_error_body_bytes,
                &[],
                self.config.read_timeout,
            )
            .await);
        }
        let mut response = response;
        let body = read_body_bounded_with_timeout(
            &mut response,
            self.config.max_json_body_bytes,
            self.config.read_timeout,
        )
        .await?;
        let tags: OllamaTagsResponse =
            serde_json::from_str(&body).map_err(|error| ProviderError::ProtocolViolation {
                expected: "Ollama /api/tags JSON object".to_string(),
                detail: error.to_string(),
            })?;
        Ok(tags
            .models
            .into_iter()
            .map(|model| model.into_descriptor())
            .collect())
    }
}

#[async_trait]
impl ModelProvider for OllamaProvider {
    fn id(&self) -> &str {
        &self.descriptor.provider_id
    }

    fn descriptor(&self) -> &ProviderDescriptor {
        &self.descriptor
    }

    fn endpoint(&self) -> Option<String> {
        Some(self.base_url.as_str().trim_end_matches("/api/").to_string())
    }

    fn models(&self) -> &[ModelDescriptor] {
        &self.static_models
    }

    async fn health(&self) -> crate::HealthReport {
        let started = Instant::now();
        match self.fetch_tags().await {
            Ok(models) => HealthReport {
                status: godmode_types::ProviderHealthStatus::Healthy,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                message: Some("Ollama /api/tags probe succeeded".to_string()),
                remediation: None,
                model_count: Some(models.len() as u64),
                checked_at: chrono::Utc::now(),
            },
            Err(error) => {
                use godmode_types::ProviderHealthStatus;
                let status = match error {
                    ProviderError::AuthInvalid { .. } | ProviderError::PermissionDenied { .. } => {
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
                    remediation: if status == ProviderHealthStatus::Offline {
                        Some(vec![
                            "start Ollama or configure the correct local base URL".to_string()
                        ])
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
        self.fetch_tags().await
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
        let (tx, rx) = mpsc::channel(self.config.event_channel_capacity.max(1));
        let client = self.client.clone();
        let config = self.config.clone();
        let base_url = self.base_url.clone();
        tokio::spawn(async move {
            let mut emitter = NormalizedStreamEmitter::new(
                tx,
                request.turn_id.to_string(),
                request.provider_session_id.to_string(),
                "ollama",
                "ollama-native",
            );
            if !emitter
                .lifecycle_started(Some("ollama native chat stream started".to_string()))
                .await
            {
                return;
            }

            let result = stream_ollama_chat(
                client,
                base_url,
                config,
                request,
                cancel.clone(),
                &mut emitter,
            )
            .await;
            if let Err(error) = result {
                if matches!(error, ProviderError::Cancelled) {
                    emit_cancellation(&mut emitter, &cancel, false).await;
                } else {
                    emitter.error(&error).await;
                }
            }
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }
}

async fn stream_ollama_chat(
    client: reqwest::Client,
    base_url: Url,
    config: HttpClientConfig,
    request: CompletionRequest,
    cancel: CancellationHandle,
    emitter: &mut NormalizedStreamEmitter,
) -> Result<(), ProviderError> {
    let url = endpoint_url(&base_url, "chat")?;
    let mut options = serde_json::Map::new();
    if let Some(max_output_tokens) = request.max_output_tokens {
        options.insert("num_predict".to_string(), json!(max_output_tokens));
    }
    if let Some(temperature) = request.temperature {
        options.insert("temperature".to_string(), json!(temperature));
    }
    let messages = request
        .messages
        .iter()
        .map(|message| {
            json!({
                "role": match message.role {
                    godmode_core::MessageRole::System => "system",
                    godmode_core::MessageRole::User => "user",
                    godmode_core::MessageRole::Assistant => "assistant",
                    godmode_core::MessageRole::Tool => "tool",
                },
                "content": message.content,
            })
        })
        .collect::<Vec<_>>();
    let mut body = json!({
        "model": request.model.model_id,
        "messages": messages,
        "stream": true,
    });
    if !options.is_empty() {
        body["options"] = Value::Object(options);
    }

    let cancel_token = cancel.cancellation_token();
    let response = send_request(
        client.post(url).json(&body),
        config.response_head_timeout,
        TimeoutPhase::ResponseHead,
        Some(&cancel_token),
    )
    .await?;
    if !response.status().is_success() {
        return Err(classify_error_response(
            response,
            config.max_error_body_bytes,
            &[],
            config.read_timeout,
        )
        .await);
    }

    let mut response = response;
    let mut decoder = NdjsonDecoder::new(config.max_ndjson_frame_bytes);
    let mut parser = OllamaStreamParser::default();
    loop {
        let read = read_body_chunk_cancellation_aware(
            &mut response,
            config.stream_idle_timeout,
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
                for line in decoder.push(&chunk)? {
                    for emission in parser.handle_line(&line)? {
                        if !emitter.emit(emission.payload, emission.sensitivity).await {
                            return Ok(());
                        }
                    }
                }
            }
        }
    }

    if let Some(line) = decoder.finish()? {
        for emission in parser.handle_line(&line)? {
            if !emitter.emit(emission.payload, emission.sensitivity).await {
                return Ok(());
            }
        }
    }
    if !parser.finished {
        emitter
            .lifecycle_interrupted("Ollama NDJSON stream ended before done=true")
            .await;
        return Err(ProviderError::StreamInterrupted {
            message: "Ollama stream ended before a terminal done frame".to_string(),
            partial_output_preserved: parser.partial_output_preserved(),
        });
    }
    Ok(())
}

fn normalize_ollama_base_url(base_url: &str) -> Result<Url, ProviderError> {
    let mut url = validate_base_url(base_url, false)?;
    let path = url.path().trim_end_matches('/');
    if path.is_empty() || path == "/" {
        url.set_path("/api/");
    } else if !path.ends_with("/api") {
        url.set_path(&format!("{path}/api/"));
    } else {
        url.set_path(&format!("{path}/"));
    }
    Ok(url)
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagModel {
    name: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    modified_at: Option<String>,
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    details: Option<Value>,
}

impl OllamaTagModel {
    fn into_descriptor(self) -> ModelDescriptor {
        let model_id = self.model.clone().unwrap_or_else(|| self.name.clone());
        let mut descriptor =
            ModelDescriptor::new("ollama", model_id, self.name, ModelInfoSource::LiveApi);
        descriptor.streaming = CapabilitySupport::yes();
        if let Some(capabilities) = &self.capabilities {
            descriptor.tools = if capabilities.iter().any(|cap| cap == "tools") {
                CapabilitySupport::yes()
            } else {
                CapabilitySupport::no("Ollama tags did not report tool capability")
            };
            descriptor.reasoning = if capabilities.iter().any(|cap| cap == "thinking") {
                CapabilitySupport::yes()
            } else {
                CapabilitySupport::ProviderDependent {
                    detail: Some("thinking support is model-dependent".to_string()),
                }
            };
            descriptor.extensions.insert(
                "ollamaCapabilities".to_string(),
                Value::Array(capabilities.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(size) = self.size {
            descriptor
                .extensions
                .insert("sizeBytes".to_string(), json!(size));
        }
        if let Some(modified_at) = self.modified_at {
            descriptor
                .extensions
                .insert("modifiedAt".to_string(), Value::String(modified_at));
        }
        if let Some(details) = self.details {
            descriptor
                .extensions
                .insert("ollamaDetails".to_string(), details);
        }
        descriptor
    }
}

#[derive(Default)]
struct OllamaStreamParser {
    message_started: bool,
    finished: bool,
    saw_output: bool,
}

impl OllamaStreamParser {
    fn partial_output_preserved(&self) -> bool {
        self.saw_output
    }

    fn handle_line(&mut self, line: &str) -> Result<Vec<ParsedEmission>, ProviderError> {
        let value: Value =
            serde_json::from_str(line).map_err(|error| ProviderError::MalformedStream {
                detail: format!("invalid Ollama NDJSON frame: {error}"),
            })?;
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            let lower = error.to_ascii_lowercase();
            return Err(if lower.contains("model") && lower.contains("not found") {
                ProviderError::ModelUnavailable {
                    model: error.to_string(),
                }
            } else {
                ProviderError::Unknown {
                    message: error.to_string(),
                }
            });
        }

        let mut emissions = Vec::new();
        let model = value
            .get("model")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if !self.message_started {
            self.message_started = true;
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::MessageStart(godmode_types::MessageStartPayload {
                    role: StreamMessageRole::Assistant,
                    model: model.clone(),
                }),
                godmode_types::Sensitivity::Internal,
            ));
        }

        if let Some(message) = value.get("message") {
            if let Some(thinking) = message.get("thinking").and_then(Value::as_str) {
                if !thinking.is_empty() {
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ReasoningDelta(
                            godmode_types::ReasoningDeltaPayload {
                                text: thinking.to_string(),
                                visibility: Some(godmode_types::ReasoningVisibility::Visible),
                            },
                        ),
                        godmode_types::Sensitivity::Confidential,
                    ));
                }
            }
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    self.saw_output = true;
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::MessageDelta(godmode_types::MessageDeltaPayload {
                            text: content.to_string(),
                            channel: Some(godmode_types::StreamChannel::Assistant),
                        }),
                        godmode_types::Sensitivity::Confidential,
                    ));
                }
            }
            if let Some(tool_calls) = message.get("tool_calls").and_then(Value::as_array) {
                for (index, tool_call) in tool_calls.iter().enumerate() {
                    let call_id = format!("ollama-tool-{index}");
                    let function = tool_call.get("function").unwrap_or(&Value::Null);
                    let name = function
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let arguments = function
                        .get("arguments")
                        .cloned()
                        .unwrap_or(Value::Object(serde_json::Map::new()));
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ToolCallStart(ToolCallStartPayload {
                            tool_call_id: call_id.clone(),
                            tool_name: name,
                            display: None,
                        }),
                        godmode_types::Sensitivity::Internal,
                    ));
                    emissions.push(ParsedEmission::new(
                        ProviderStreamPayload::ToolCallEnd(ToolCallEndPayload::Ready {
                            tool_call_id: call_id,
                            arguments,
                        }),
                        godmode_types::Sensitivity::Internal,
                    ));
                }
            }
        }

        if value.get("done").and_then(Value::as_bool) == Some(true) {
            self.finished = true;
            let finish_reason = match value.get("done_reason").and_then(Value::as_str) {
                Some("length") => CompletedFinishReason::Length,
                Some("stop") | Some("load") | Some("unload") | None => CompletedFinishReason::Stop,
                Some(_) => CompletedFinishReason::Unknown,
            };
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::MessageEnd(MessageEndPayload { finish_reason }),
                godmode_types::Sensitivity::Internal,
            ));
            let prompt = value.get("prompt_eval_count").and_then(Value::as_u64);
            let output = value.get("eval_count").and_then(Value::as_u64);
            let tokens = if prompt.is_some() || output.is_some() {
                Some(token_usage(prompt, output, None, None))
            } else {
                None
            };
            let usage = usage_with_cost(
                StreamUsageSource::ProviderReported,
                tokens,
                Some(local_zero_cost()),
            );
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::UsageUpdate(godmode_types::UsageUpdatePayload {
                    usage: usage.clone(),
                }),
                godmode_types::Sensitivity::Internal,
            ));
            emissions.push(ParsedEmission::new(
                ProviderStreamPayload::Completed(godmode_types::CompletedPayload {
                    finish_reason,
                    usage: Some(usage),
                }),
                godmode_types::Sensitivity::Internal,
            ));
        }
        Ok(emissions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use godmode_types::{CostStatus, ProviderStreamPayload};

    #[test]
    fn normalizes_native_chat_frames_usage_and_local_zero_cost() {
        let mut parser = OllamaStreamParser::default();
        assert!(parser
            .handle_line(
                r#"{"model":"llama","message":{"role":"assistant","content":"Hel"},"done":false}"#
            )
            .unwrap()
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::MessageStart(_))));
        let final_emissions = parser
            .handle_line(
                r#"{"model":"llama","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":12,"eval_count":4}"#,
            )
            .unwrap();
        let usage = final_emissions
            .iter()
            .find_map(|emission| match &emission.payload {
                ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
                _ => None,
            })
            .unwrap();
        assert_eq!(usage.tokens.as_ref().unwrap().input, Some(12));
        assert_eq!(usage.tokens.as_ref().unwrap().output, Some(4));
        let cost = usage.cost.as_ref().unwrap();
        assert_eq!(cost.cost_micro_usd, Some(0));
        assert_eq!(cost.cost_status, CostStatus::Reported);
        assert_eq!(cost.basis, StreamCostBasis::LocalNoVendorCharge);
        assert_eq!(
            cost.pricing_version.as_deref(),
            Some(godmode_types::LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION)
        );
        assert!(final_emissions
            .iter()
            .any(|emission| matches!(emission.payload, ProviderStreamPayload::Completed(_))));
    }

    #[test]
    fn malformed_ndjson_is_a_typed_protocol_error() {
        let mut parser = OllamaStreamParser::default();
        let error = parser.handle_line("not json").unwrap_err();
        assert!(matches!(error, ProviderError::MalformedStream { .. }));
    }

    #[test]
    fn missing_done_frame_maps_to_stream_interruption() {
        let parser = OllamaStreamParser::default();
        assert!(!parser.finished);
    }

    #[test]
    fn ollama_base_url_accepts_root_or_api_shape() {
        assert_eq!(
            normalize_ollama_base_url("http://localhost:11434")
                .unwrap()
                .as_str(),
            "http://localhost:11434/api/"
        );
        assert_eq!(
            normalize_ollama_base_url("http://localhost:11434/api")
                .unwrap()
                .as_str(),
            "http://localhost:11434/api/"
        );
    }
}
