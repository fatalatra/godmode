use godmode_types::{
    CompletedFinishReason, CompletedPayload, EventId, MessageDeltaPayload, Provenance,
    ProvenanceSource, ProviderStreamEvent, ProviderStreamEventType, ProviderStreamPayload,
    Sensitivity, StreamChannel, StreamTokenUsage, StreamUsage, StreamUsageScope, StreamUsageSource,
};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliAgentKind {
    ClaudeCode,
    Codex,
}

impl CliAgentKind {
    pub fn runtime_id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code-cli",
            Self::Codex => "codex-cli",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedCliOutput {
    pub events: Vec<ProviderStreamEvent>,
    pub parse_warnings: Vec<String>,
    pub unmapped_frame_count: usize,
    pub external_session_id: Option<String>,
}

pub fn parse_structured_jsonl(
    kind: CliAgentKind,
    stdout: &str,
    turn_id: &str,
    provider_session_id: &str,
) -> ParsedCliOutput {
    let mut parsed = ParsedCliOutput::default();
    let mut sequence = 0_u64;
    for (index, line) in stdout.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            parsed.parse_warnings.push(format!(
                "line {} is not valid JSON: {}",
                index + 1,
                bounded(line, 120)
            ));
            continue;
        };
        let frame_type = value.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            CliAgentKind::ClaudeCode => parse_claude_frame(
                frame_type,
                &value,
                turn_id,
                provider_session_id,
                &mut sequence,
                &mut parsed,
            ),
            CliAgentKind::Codex => parse_codex_frame(
                frame_type,
                &value,
                turn_id,
                provider_session_id,
                &mut sequence,
                &mut parsed,
            ),
        }
    }
    parsed
}

fn parse_claude_frame(
    frame_type: &str,
    value: &Value,
    turn_id: &str,
    provider_session_id: &str,
    sequence: &mut u64,
    parsed: &mut ParsedCliOutput,
) {
    match frame_type {
        "system" => {
            if let Some(session_id) = value.get("session_id").and_then(Value::as_str) {
                parsed.external_session_id = Some(session_id.to_string());
            }
        }
        "assistant" => {
            let texts = value
                .get("message")
                .and_then(|message| message.get("content"))
                .and_then(Value::as_array)
                .map(|content| {
                    content
                        .iter()
                        .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for text in texts {
                push_event(
                    parsed,
                    sequence,
                    turn_id,
                    provider_session_id,
                    ProviderStreamEventType::MessageDelta,
                    ProviderStreamPayload::MessageDelta(MessageDeltaPayload {
                        text: text.to_string(),
                        channel: Some(StreamChannel::Assistant),
                    }),
                );
            }
        }
        "result" => {
            let is_error = value
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !is_error {
                if let Some(session_id) = value.get("session_id").and_then(Value::as_str) {
                    parsed.external_session_id = Some(session_id.to_string());
                }
                let usage = claude_usage(value.get("usage"));
                push_event(
                    parsed,
                    sequence,
                    turn_id,
                    provider_session_id,
                    ProviderStreamEventType::Completed,
                    ProviderStreamPayload::Completed(CompletedPayload {
                        finish_reason: CompletedFinishReason::Stop,
                        usage,
                    }),
                );
            }
        }
        _ => parsed.unmapped_frame_count += 1,
    }
}

fn parse_codex_frame(
    frame_type: &str,
    value: &Value,
    turn_id: &str,
    provider_session_id: &str,
    sequence: &mut u64,
    parsed: &mut ParsedCliOutput,
) {
    match frame_type {
        "thread.started" => {
            if let Some(thread_id) = value.get("thread_id").and_then(Value::as_str) {
                parsed.external_session_id = Some(thread_id.to_string());
            }
        }
        "item.completed" => {
            let item = value.get("item");
            let item_type = item
                .and_then(|item| item.get("type"))
                .and_then(Value::as_str);
            if matches!(item_type, Some("agent_message") | Some("message")) {
                if let Some(text) = item
                    .and_then(|item| item.get("text"))
                    .and_then(Value::as_str)
                {
                    push_event(
                        parsed,
                        sequence,
                        turn_id,
                        provider_session_id,
                        ProviderStreamEventType::MessageDelta,
                        ProviderStreamPayload::MessageDelta(MessageDeltaPayload {
                            text: text.to_string(),
                            channel: Some(StreamChannel::Assistant),
                        }),
                    );
                }
            } else {
                parsed.unmapped_frame_count += 1;
            }
        }
        "turn.completed" => {
            let usage = codex_usage(value.get("usage"));
            push_event(
                parsed,
                sequence,
                turn_id,
                provider_session_id,
                ProviderStreamEventType::Completed,
                ProviderStreamPayload::Completed(CompletedPayload {
                    finish_reason: CompletedFinishReason::Stop,
                    usage,
                }),
            );
        }
        _ => parsed.unmapped_frame_count += 1,
    }
}

fn claude_usage(value: Option<&Value>) -> Option<StreamUsage> {
    let value = value?;
    let tokens = StreamTokenUsage {
        input: number_field(value, "input_tokens"),
        output: number_field(value, "output_tokens"),
        cached_input: number_field(value, "cache_read_input_tokens"),
        cache_write: number_field(value, "cache_creation_input_tokens"),
        ..StreamTokenUsage::default()
    };
    usage_from_tokens(tokens)
}

fn codex_usage(value: Option<&Value>) -> Option<StreamUsage> {
    let value = value?;
    let tokens = StreamTokenUsage {
        input: number_field(value, "input_tokens"),
        output: number_field(value, "output_tokens"),
        cached_input: number_field(value, "cached_input_tokens"),
        reasoning_output: number_field(value, "reasoning_output_tokens"),
        ..StreamTokenUsage::default()
    };
    usage_from_tokens(tokens)
}

fn usage_from_tokens(tokens: StreamTokenUsage) -> Option<StreamUsage> {
    let has_tokens = tokens.input.is_some()
        || tokens.output.is_some()
        || tokens.cached_input.is_some()
        || tokens.cache_write.is_some()
        || tokens.reasoning_output.is_some();
    has_tokens.then_some(StreamUsage {
        source: StreamUsageSource::RuntimeReported,
        scope: StreamUsageScope::Turn,
        tokens: Some(tokens),
        actions: None,
        cost: None,
    })
}

fn number_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn push_event(
    parsed: &mut ParsedCliOutput,
    sequence: &mut u64,
    turn_id: &str,
    provider_session_id: &str,
    event_type: ProviderStreamEventType,
    payload: ProviderStreamPayload,
) {
    let mut provenance = Provenance::new(ProvenanceSource::Provider, true);
    provenance.source_id = Some("cli-agent".to_string());
    parsed.events.push(ProviderStreamEvent {
        event_version: ProviderStreamEvent::VERSION,
        id: EventId::new().to_string(),
        event_type,
        turn_id: turn_id.to_string(),
        provider_session_id: provider_session_id.to_string(),
        sequence: *sequence,
        occurred_at: chrono::Utc::now(),
        payload,
        provider_extension: None,
        sensitivity: Sensitivity::UntrustedTarget,
        provenance,
        redaction: None,
    });
    *sequence += 1;
}

fn bounded(value: &str, max_chars: usize) -> String {
    let mut output = value.chars().take(max_chars).collect::<String>();
    if value.chars().count() > max_chars {
        output.push('…');
    }
    output
}
