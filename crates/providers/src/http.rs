use crate::error::{ProviderError, TimeoutPhase};
use reqwest::header::RETRY_AFTER;
use reqwest::{RequestBuilder, Response, StatusCode, Url};
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub connect_timeout: Duration,
    pub response_head_timeout: Duration,
    pub read_timeout: Duration,
    pub stream_idle_timeout: Duration,
    pub event_channel_capacity: usize,
    pub max_sse_event_bytes: usize,
    pub max_ndjson_frame_bytes: usize,
    pub max_error_body_bytes: usize,
    pub max_json_body_bytes: usize,
    pub user_agent: String,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            response_head_timeout: Duration::from_secs(15),
            read_timeout: Duration::from_secs(15),
            stream_idle_timeout: Duration::from_secs(60),
            event_channel_capacity: 64,
            max_sse_event_bytes: 1024 * 1024,
            max_ndjson_frame_bytes: 1024 * 1024,
            max_error_body_bytes: 8 * 1024,
            max_json_body_bytes: 8 * 1024 * 1024,
            user_agent: concat!("godmode/", env!("CARGO_PKG_VERSION")).to_string(),
        }
    }
}

pub fn build_http_client(config: &HttpClientConfig) -> Result<reqwest::Client, ProviderError> {
    reqwest::Client::builder()
        .connect_timeout(config.connect_timeout)
        .pool_max_idle_per_host(8)
        .user_agent(config.user_agent.clone())
        // Credential-bearing provider calls must not be silently redirected across origins.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| ProviderError::Transport(redact_text(&error.to_string(), &[])))
}

pub fn validate_base_url(base_url: &str, allow_insecure_http: bool) -> Result<Url, ProviderError> {
    let mut url = Url::parse(base_url).map_err(|error| ProviderError::EndpointMisconfigured {
        message: format!("invalid base URL: {error}"),
    })?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ProviderError::EndpointMisconfigured {
            message: "base URL must not contain userinfo or embedded credentials".to_string(),
        });
    }
    match url.scheme() {
        "https" => {}
        "http" if allow_insecure_http || is_local_host(&url) => {}
        "http" => {
            return Err(ProviderError::EndpointMisconfigured {
                message: "non-local HTTP provider endpoints require explicit insecure HTTP opt-in"
                    .to_string(),
            })
        }
        scheme => {
            return Err(ProviderError::EndpointMisconfigured {
                message: format!("unsupported provider URL scheme `{scheme}`"),
            })
        }
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

fn is_local_host(url: &Url) -> bool {
    matches!(
        url.host_str().map(|host| host.to_ascii_lowercase()),
        Some(host)
            if host == "localhost"
                || host == "127.0.0.1"
                || host == "::1"
                || host.ends_with(".localhost")
    )
}

pub fn endpoint_url(base: &Url, path: &str) -> Result<Url, ProviderError> {
    base.join(path.trim_start_matches('/'))
        .map_err(|error| ProviderError::EndpointMisconfigured {
            message: format!("could not construct provider endpoint `{path}`: {error}"),
        })
}

pub async fn send_request(
    request: RequestBuilder,
    timeout_duration: Duration,
    phase: TimeoutPhase,
    cancel: Option<&CancellationToken>,
) -> Result<Response, ProviderError> {
    let send = request.send();
    let result = if let Some(cancel) = cancel {
        tokio::select! {
            _ = cancel.cancelled() => return Err(ProviderError::Cancelled),
            result = timeout(timeout_duration, send) => result,
        }
    } else {
        timeout(timeout_duration, send).await
    };

    match result {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(error)) => Err(map_reqwest_error(error, phase)),
        Err(_) => Err(ProviderError::Timeout { phase }),
    }
}

fn map_reqwest_error(error: reqwest::Error, phase: TimeoutPhase) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout { phase }
    } else if error.is_connect() || error.is_request() {
        ProviderError::EndpointUnreachable {
            message: redact_text(&error.to_string(), &[]),
        }
    } else {
        ProviderError::Transport(redact_text(&error.to_string(), &[]))
    }
}

pub async fn read_body_bounded(
    response: &mut Response,
    max_bytes: usize,
) -> Result<String, ProviderError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| ProviderError::Transport(redact_text(&error.to_string(), &[])))?
    {
        let remaining = max_bytes.saturating_sub(bytes.len());
        if remaining == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if bytes.len() >= max_bytes {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

pub async fn read_body_bounded_with_timeout(
    response: &mut Response,
    max_bytes: usize,
    timeout_duration: Duration,
) -> Result<String, ProviderError> {
    timeout(timeout_duration, read_body_bounded(response, max_bytes))
        .await
        .map_err(|_| ProviderError::Timeout {
            phase: TimeoutPhase::ReadBody,
        })?
}

pub async fn classify_error_response(
    mut response: Response,
    max_body_bytes: usize,
    secret_material: &[String],
    read_timeout: Duration,
) -> ProviderError {
    let status = response.status();
    let retry_after_ms = retry_after_ms(&response);
    let body = read_body_bounded_with_timeout(&mut response, max_body_bytes, read_timeout)
        .await
        .unwrap_or_else(|_| "<error body unavailable>".to_string());
    let body = redact_text(&body, secret_material);
    let body = compact_body(&body, 768);
    let lower = body.to_ascii_lowercase();
    let message = if body.is_empty() {
        format!("HTTP {}", status.as_u16())
    } else {
        format!("HTTP {}: {}", status.as_u16(), body)
    };

    match status {
        StatusCode::UNAUTHORIZED => ProviderError::AuthInvalid {
            status: Some(status.as_u16()),
            message,
        },
        StatusCode::PAYMENT_REQUIRED => ProviderError::QuotaExhausted {
            retry_after_ms,
            message,
        },
        StatusCode::FORBIDDEN
            if lower.contains("quota")
                || lower.contains("credit")
                || lower.contains("budget")
                || lower.contains("spend") =>
        {
            ProviderError::QuotaExhausted {
                retry_after_ms,
                message,
            }
        }
        StatusCode::FORBIDDEN => ProviderError::PermissionDenied { message },
        StatusCode::NOT_FOUND if lower.contains("model") => ProviderError::ModelUnavailable {
            model: compact_body(&body, 120),
        },
        StatusCode::REQUEST_TIMEOUT => ProviderError::Timeout {
            phase: TimeoutPhase::ResponseHead,
        },
        StatusCode::TOO_MANY_REQUESTS => ProviderError::RateLimited {
            retry_after_ms,
            message,
        },
        status if status.is_server_error() => ProviderError::ProviderOverloaded {
            retryable: true,
            message,
        },
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
            ProviderError::EndpointMisconfigured { message }
        }
        _ => ProviderError::Unknown { message },
    }
}

fn retry_after_ms(response: &Response) -> Option<u64> {
    response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .map(|seconds| seconds.saturating_mul(1000))
}

fn compact_body(body: &str, max_chars: usize) -> String {
    let compact = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() <= max_chars {
        compact
    } else {
        format!("{}…", compact.chars().take(max_chars).collect::<String>())
    }
}

pub enum BodyRead {
    Chunk(Vec<u8>),
    End,
    Cancelled,
}

pub async fn read_body_chunk_cancellation_aware(
    response: &mut Response,
    idle_timeout: Duration,
    cancel: &CancellationToken,
) -> Result<BodyRead, ProviderError> {
    let read = response.chunk();
    let result = tokio::select! {
        _ = cancel.cancelled() => return Ok(BodyRead::Cancelled),
        result = timeout(idle_timeout, read) => result,
    };
    match result {
        Ok(Ok(Some(chunk))) => Ok(BodyRead::Chunk(chunk.to_vec())),
        Ok(Ok(None)) => Ok(BodyRead::End),
        Ok(Err(error)) => Err(map_reqwest_error(error, TimeoutPhase::StreamIdle)),
        Err(_) => Err(ProviderError::Timeout {
            phase: TimeoutPhase::StreamIdle,
        }),
    }
}

pub fn redact_provider_error(
    error: ProviderError,
    exact_secret_material: &[String],
) -> ProviderError {
    fn redacted(value: &str, exact_secret_material: &[String]) -> String {
        redact_text(value, exact_secret_material)
    }

    match error {
        ProviderError::DuplicateProvider(value) => {
            ProviderError::DuplicateProvider(redacted(&value, exact_secret_material))
        }
        ProviderError::MissingProvider(value) => {
            ProviderError::MissingProvider(redacted(&value, exact_secret_material))
        }
        ProviderError::UnsupportedModel { provider, model } => ProviderError::UnsupportedModel {
            provider: redacted(&provider, exact_secret_material),
            model: redacted(&model, exact_secret_material),
        },
        ProviderError::Cancelled => ProviderError::Cancelled,
        ProviderError::Transport(message) => {
            ProviderError::Transport(redacted(&message, exact_secret_material))
        }
        ProviderError::AuthMissingDetail(message) => {
            ProviderError::AuthMissingDetail(redacted(&message, exact_secret_material))
        }
        ProviderError::AuthInvalid { status, message } => ProviderError::AuthInvalid {
            status,
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::PermissionDenied { message } => ProviderError::PermissionDenied {
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::EndpointUnreachable { message } => ProviderError::EndpointUnreachable {
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::EndpointMisconfigured { message } => ProviderError::EndpointMisconfigured {
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::RateLimited {
            retry_after_ms,
            message,
        } => ProviderError::RateLimited {
            retry_after_ms,
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::QuotaExhausted {
            retry_after_ms,
            message,
        } => ProviderError::QuotaExhausted {
            retry_after_ms,
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::ProviderOverloaded { retryable, message } => {
            ProviderError::ProviderOverloaded {
                retryable,
                message: redacted(&message, exact_secret_material),
            }
        }
        ProviderError::Timeout { phase } => ProviderError::Timeout { phase },
        ProviderError::StreamInterrupted {
            message,
            partial_output_preserved,
        } => ProviderError::StreamInterrupted {
            message: redacted(&message, exact_secret_material),
            partial_output_preserved,
        },
        ProviderError::ProtocolViolation { expected, detail } => ProviderError::ProtocolViolation {
            expected: redacted(&expected, exact_secret_material),
            detail: redacted(&detail, exact_secret_material),
        },
        ProviderError::MalformedStream { detail } => ProviderError::MalformedStream {
            detail: redacted(&detail, exact_secret_material),
        },
        ProviderError::CapabilityUnavailable {
            capability,
            message,
        } => ProviderError::CapabilityUnavailable {
            capability: redacted(&capability, exact_secret_material),
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::ModelUnavailable { model } => ProviderError::ModelUnavailable {
            model: redacted(&model, exact_secret_material),
        },
        ProviderError::SecretUnavailable { reference } => ProviderError::SecretUnavailable {
            reference: redacted(&reference, exact_secret_material),
        },
        ProviderError::Misconfigured { message } => ProviderError::Misconfigured {
            message: redacted(&message, exact_secret_material),
        },
        ProviderError::Unknown { message } => ProviderError::Unknown {
            message: redacted(&message, exact_secret_material),
        },
    }
}

pub fn redact_text(input: &str, exact_secret_material: &[String]) -> String {
    let mut output = input.to_string();
    for secret in exact_secret_material {
        if !secret.is_empty() {
            output = output.replace(secret, "[redacted-secret]");
        }
    }
    output = redact_key_value_patterns(&output);
    output = redact_token_shapes(&output);
    output
}

fn redact_key_value_patterns(input: &str) -> String {
    let sensitive_names = [
        "authorization",
        "x-api-key",
        "api-key",
        "api_key",
        "apikey",
        "access_token",
        "access-token",
        "auth-token",
        "auth_token",
    ];
    let lower = input.to_ascii_lowercase();
    let mut output = String::with_capacity(input.len());
    let mut copied = 0usize;
    let mut search_from = 0usize;

    while search_from < input.len() {
        let mut next_match: Option<(usize, usize)> = None;
        for name in sensitive_names {
            let mut name_search_from = search_from;
            while let Some(relative) = lower[name_search_from..].find(name) {
                let name_start = name_search_from + relative;
                let name_end = name_start + name.len();
                let mut cursor = name_end;
                while matches!(lower.as_bytes().get(cursor), Some(b' ' | b'\t')) {
                    cursor += 1;
                }
                if matches!(lower.as_bytes().get(cursor), Some(b':' | b'=')) {
                    cursor += 1;
                    while matches!(lower.as_bytes().get(cursor), Some(b' ' | b'\t')) {
                        cursor += 1;
                    }
                    if lower[cursor..].starts_with("bearer ") {
                        cursor += "bearer ".len();
                    }
                    let candidate = (name_start, cursor);
                    if next_match.is_none_or(|current| candidate.0 < current.0) {
                        next_match = Some(candidate);
                    }
                    break;
                }
                name_search_from = name_end;
            }
        }

        let Some((_, value_start)) = next_match else {
            break;
        };
        output.push_str(&input[copied..value_start]);
        let mut value_end = value_start;
        for (offset, character) in input[value_start..].char_indices() {
            if character.is_whitespace() || matches!(character, ',' | ';' | '&' | '}' | ']') {
                break;
            }
            value_end = value_start + offset + character.len_utf8();
        }
        if value_end == value_start {
            value_end = input.len();
        }
        output.push_str("[redacted]");
        copied = value_end;
        search_from = value_end;
    }
    output.push_str(&input[copied..]);
    output
}

fn redact_token_shapes(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut token = String::new();
    for character in input.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '=') {
            token.push(character);
        } else {
            push_redacted_token(&mut output, &token);
            token.clear();
            output.push(character);
        }
    }
    push_redacted_token(&mut output, &token);
    output
}

fn push_redacted_token(output: &mut String, token: &str) {
    if token.is_empty() {
        return;
    }
    let lower = token.to_ascii_lowercase();
    let is_provider_key = lower.starts_with("sk-")
        || lower.starts_with("sk-or-")
        || lower.starts_with("cog_")
        || lower.starts_with("pk-")
        || lower.starts_with("api-");
    let is_jwt = token.matches('.').count() == 2
        && token.len() > 24
        && token.split('.').all(|part| {
            part.len() >= 4
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        });
    if is_provider_key || is_jwt {
        output.push_str("[redacted-key]");
    } else {
        output.push_str(token);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SseDecoder {
    buffer: Vec<u8>,
    data: String,
    event: String,
    id: Option<String>,
    pending_event_bytes: usize,
    max_event_bytes: usize,
}

impl SseDecoder {
    pub fn new(max_event_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            data: String::new(),
            event: String::new(),
            id: None,
            pending_event_bytes: 0,
            max_event_bytes,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseFrame>, ProviderError> {
        self.buffer.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while let Some((line_end, next)) = self.find_line_end() {
            let line_bytes = self.buffer[..line_end].to_vec();
            self.buffer.drain(..next);
            self.pending_event_bytes = self
                .pending_event_bytes
                .saturating_add(line_bytes.len().saturating_add(1));
            if self.pending_event_bytes > self.max_event_bytes {
                return Err(ProviderError::MalformedStream {
                    detail: format!("SSE event exceeded {} bytes", self.max_event_bytes),
                });
            }
            let line =
                std::str::from_utf8(&line_bytes).map_err(|_| ProviderError::MalformedStream {
                    detail: "SSE line was not valid UTF-8".to_string(),
                })?;
            if let Some(frame) = self.process_line(line)? {
                frames.push(frame);
            }
        }
        if self.buffer.len() > self.max_event_bytes {
            return Err(ProviderError::MalformedStream {
                detail: format!("SSE line exceeded {} bytes", self.max_event_bytes),
            });
        }
        Ok(frames)
    }

    pub fn finish(&mut self) -> Result<Vec<SseFrame>, ProviderError> {
        if !self.buffer.is_empty() || !self.data.is_empty() {
            return Err(ProviderError::StreamInterrupted {
                message: "SSE stream ended with an incomplete frame".to_string(),
                partial_output_preserved: true,
            });
        }
        Ok(Vec::new())
    }

    fn find_line_end(&self) -> Option<(usize, usize)> {
        for (index, byte) in self.buffer.iter().enumerate() {
            match byte {
                b'\n' => return Some((index, index + 1)),
                b'\r' => {
                    if index + 1 >= self.buffer.len() {
                        return None;
                    }
                    if self.buffer[index + 1] == b'\n' {
                        return Some((index, index + 2));
                    }
                    return Some((index, index + 1));
                }
                _ => {}
            }
        }
        None
    }

    fn process_line(&mut self, line: &str) -> Result<Option<SseFrame>, ProviderError> {
        if line.is_empty() {
            return Ok(self.dispatch());
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, raw_value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => {
                self.data.push_str(raw_value);
                self.data.push('\n');
            }
            "event" => self.event = raw_value.to_string(),
            "id" if !raw_value.contains('\0') => self.id = Some(raw_value.to_string()),
            "retry" | "id" => {}
            _ => {}
        }
        Ok(None)
    }

    fn dispatch(&mut self) -> Option<SseFrame> {
        self.pending_event_bytes = 0;
        if self.data.is_empty() {
            self.event.clear();
            return None;
        }
        if self.data.ends_with('\n') {
            self.data.pop();
        }
        let frame = SseFrame {
            event: if self.event.is_empty() {
                "message".to_string()
            } else {
                std::mem::take(&mut self.event)
            },
            data: std::mem::take(&mut self.data),
            id: self.id.clone(),
        };
        Some(frame)
    }
}

#[derive(Debug, Clone)]
pub struct NdjsonDecoder {
    buffer: Vec<u8>,
    max_frame_bytes: usize,
}

impl NdjsonDecoder {
    pub fn new(max_frame_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_frame_bytes,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, ProviderError> {
        self.buffer.extend_from_slice(chunk);
        let mut lines = Vec::new();
        while let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let mut line = self.buffer.drain(..=position).collect::<Vec<_>>();
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() {
                continue;
            }
            lines.push(
                String::from_utf8(line).map_err(|_| ProviderError::MalformedStream {
                    detail: "NDJSON frame was not valid UTF-8".to_string(),
                })?,
            );
        }
        if self.buffer.len() > self.max_frame_bytes {
            return Err(ProviderError::MalformedStream {
                detail: format!("NDJSON frame exceeded {} bytes", self.max_frame_bytes),
            });
        }
        Ok(lines)
    }

    pub fn finish(&mut self) -> Result<Option<String>, ProviderError> {
        if self.buffer.is_empty() {
            return Ok(None);
        }
        let mut line = std::mem::take(&mut self.buffer);
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        String::from_utf8(line)
            .map(Some)
            .map_err(|_| ProviderError::MalformedStream {
                detail: "final NDJSON frame was not valid UTF-8".to_string(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_handles_multiple_secret_shapes_without_leaking() {
        let jwt = concat!("eyJhb", "GciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJVadQssw5c");
        let input = format!(
            "Authorization: Bearer opaque-one; x-api-key=opaque-two; token sk-live-abcdef123456 cog_testsecret jwt {jwt}"
        );
        let redacted = redact_text(&input, &[]);
        for forbidden in [
            "opaque-one",
            "opaque-two",
            "sk-live-abcdef123456",
            "cog_testsecret",
            jwt,
        ] {
            assert!(
                !redacted.contains(forbidden),
                "leaked {forbidden}: {redacted}"
            );
        }
    }

    #[test]
    fn sse_decoder_handles_multiline_events_and_ids() {
        let mut decoder = SseDecoder::new(1024);
        let frames = decoder
            .push(b"event: delta\nid: 7\ndata: hello\ndata: world\n\n")
            .unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].event, "delta");
        assert_eq!(frames[0].data, "hello\nworld");
        assert_eq!(frames[0].id.as_deref(), Some("7"));
    }

    #[test]
    fn sse_decoder_is_incremental_and_bounded() {
        let mut decoder = SseDecoder::new(32);
        assert!(decoder.push(b"data: hello").unwrap().is_empty());
        let frames = decoder.push(b" world\n\n").unwrap();
        assert_eq!(frames[0].data, "hello world");

        let mut bounded = SseDecoder::new(8);
        let error = bounded.push(b"data: 123456789\n\n").unwrap_err();
        assert!(matches!(error, ProviderError::MalformedStream { .. }));
    }

    #[test]
    fn ndjson_decoder_accepts_final_frame_without_newline() {
        let mut decoder = NdjsonDecoder::new(1024);
        assert_eq!(decoder.push(b"{\"a\":1}\n").unwrap(), vec!["{\"a\":1}"]);
        assert!(decoder.push(b"{\"b\":2}").unwrap().is_empty());
        assert_eq!(decoder.finish().unwrap().as_deref(), Some("{\"b\":2}"));
    }

    #[test]
    fn redaction_removes_authorization_keys_and_exact_material() {
        let redacted = redact_text(
            "Authorization: Bearer sk-or-v1-abcdef1234567890 token=abc api_key=zzzz",
            &["zzzz".to_string()],
        );
        assert!(!redacted.contains("sk-or-v1"));
        assert!(!redacted.contains("abcdef1234567890"));
        assert!(!redacted.contains("zzzz"));
        assert!(redacted.contains("[redacted"));

        let opaque = redact_text("Authorization: Bearer opaque-token abc", &[]);
        assert!(!opaque.contains("opaque-token"), "{opaque}");
        assert!(opaque.contains("Authorization: Bearer [redacted]"));
    }
}
