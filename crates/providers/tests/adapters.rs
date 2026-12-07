use async_trait::async_trait;
use godmode_core::{CancellationHandle, CancellationTarget};
use godmode_providers::{
    AnthropicConfig, AnthropicProvider, ChatMessage, CompletionRequest, HttpClientConfig,
    ModelDescriptor, ModelInfoSource, ModelProvider, OllamaProvider, OpenAiCompatibleConfig,
    OpenAiCompatibleProvider, OpenAiResponsesConfig, OpenAiResponsesProvider, ProviderError,
    ProviderStream, SecretReference, SecretResolver,
};
use godmode_types::{
    CancellationReason, CancellationTokenState, CostStatus, ProviderSessionId, ProviderStreamEvent,
    ProviderStreamPayload, StreamCostBasis, TurnId,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tokio_stream::StreamExt;

#[derive(Clone)]
struct TestSecretResolver {
    secret: String,
}

#[async_trait]
impl SecretResolver for TestSecretResolver {
    async fn resolve_secret(&self, reference: &SecretReference) -> Result<String, ProviderError> {
        if reference.as_str().contains("test") {
            Ok(self.secret.clone())
        } else {
            Err(ProviderError::SecretUnavailable {
                reference: reference.as_str().to_string(),
            })
        }
    }
}

#[derive(Clone)]
struct Route {
    method: &'static str,
    path: &'static str,
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    hold_open: bool,
}

struct TestServer {
    base_url: String,
    shutdown: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn start_server(routes: Vec<Route>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let thread_shutdown = shutdown.clone();
    let thread_requests = requests.clone();
    let handle = thread::spawn(move || {
        while !thread_shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .unwrap();
                    let mut request_bytes = Vec::new();
                    let mut buffer = [0u8; 8192];
                    for _ in 0..8 {
                        match stream.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(count) => {
                                request_bytes.extend_from_slice(&buffer[..count]);
                                if request_bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let request = String::from_utf8_lossy(&request_bytes).to_string();
                    let first_line = request.lines().next().unwrap_or("").to_string();
                    let headers = request
                        .lines()
                        .take_while(|line| !line.is_empty())
                        .skip(1)
                        .collect::<Vec<_>>()
                        .join("\n");
                    thread_requests
                        .lock()
                        .unwrap()
                        .push(format!("{first_line}\n{headers}"));
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("").split('?').next().unwrap_or("");
                    let Some(route) = routes
                        .iter()
                        .find(|route| route.method == method && route.path == path)
                    else {
                        write_complete_response(&mut stream, 404, &[], "{\"error\":\"not found\"}");
                        continue;
                    };
                    if route.hold_open {
                        write_headers(&mut stream, route.status, &route.headers, None);
                        let _ = stream.write_all(route.body.as_bytes());
                        let _ = stream.flush();
                        while !thread_shutdown.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(10));
                            if stream.write_all(b"").is_err() {
                                break;
                            }
                        }
                    } else {
                        write_complete_response(
                            &mut stream,
                            route.status,
                            &route.headers,
                            &route.body,
                        );
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    TestServer {
        base_url: format!("http://{addr}"),
        shutdown,
        requests,
        handle: Some(handle),
    }
}

fn write_headers(
    stream: &mut std::net::TcpStream,
    status: u16,
    headers: &[(String, String)],
    content_length: Option<usize>,
) {
    let reason = match status {
        200 => "OK",
        429 => "Too Many Requests",
        404 => "Not Found",
        _ => "Status",
    };
    write!(stream, "HTTP/1.1 {status} {reason}\r\n").unwrap();
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n").unwrap();
    }
    if let Some(length) = content_length {
        write!(stream, "content-length: {length}\r\n").unwrap();
    }
    write!(stream, "connection: close\r\n\r\n").unwrap();
}

fn write_complete_response(
    stream: &mut std::net::TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &str,
) {
    write_headers(stream, status, headers, Some(body.len()));
    stream.write_all(body.as_bytes()).unwrap();
    stream.flush().unwrap();
}

fn test_cancellation() -> CancellationHandle {
    CancellationHandle::new(CancellationTarget::Turn, "adapter-test-turn", 1)
}

fn stream_request(model_id: &str) -> CompletionRequest {
    let mut model = ModelDescriptor::new(
        "test-provider",
        model_id,
        model_id,
        ModelInfoSource::UserConfigured,
    );
    model.streaming = godmode_providers::CapabilitySupport::yes();
    CompletionRequest {
        turn_id: TurnId::new(),
        provider_session_id: ProviderSessionId::new(),
        model,
        messages: vec![ChatMessage::user("say hello")],
        max_output_tokens: Some(32),
        temperature: None,
    }
}

async fn collect_events(mut stream: ProviderStream) -> Vec<ProviderStreamEvent> {
    let mut events = Vec::new();
    while let Some(event) = stream.next().await {
        events.push(event.unwrap());
    }
    events
}

fn validate_provider_events(events: &[ProviderStreamEvent]) {
    let schema_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/provider-stream-event.schema.json");
    let schema =
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(schema_path).unwrap())
            .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let mut previous = None;
    let mut terminal_count = 0;
    assert_eq!(
        events.first().map(|event| event.sequence),
        Some(0),
        "stream attempt sequence must start at zero"
    );
    for event in events {
        event.validate_type_payload_alignment().unwrap();
        let json = serde_json::to_value(event).unwrap();
        if let Err(error) = validator.validate(&json) {
            panic!("provider event failed schema validation: {error}");
        }
        if let Some(previous) = previous {
            assert!(event.sequence > previous, "event sequence regressed");
        }
        previous = Some(event.sequence);
        if event.event_type.is_terminal_truth() {
            terminal_count += 1;
        }
    }
    assert_eq!(
        terminal_count, 1,
        "exactly one terminal event must be emitted"
    );
}

fn fast_http() -> HttpClientConfig {
    // Timeouts are upper bounds, not speed knobs: parallel workspace test runs
    // load the machine enough that sub-second connect timeouts flake against
    // loopback mock servers, while healthy mocks answer in milliseconds anyway.
    HttpClientConfig {
        connect_timeout: Duration::from_secs(5),
        response_head_timeout: Duration::from_secs(10),
        read_timeout: Duration::from_secs(10),
        stream_idle_timeout: Duration::from_secs(5),
        ..HttpClientConfig::default()
    }
}

fn openai_provider(base_url: String, secret: &str) -> OpenAiCompatibleProvider {
    let reference = SecretReference::new("secret://godmode/test-openrouter").unwrap();
    let mut config = OpenAiCompatibleConfig::openrouter(reference, "test");
    config.account.base_url = base_url;
    config.http = fast_http();
    OpenAiCompatibleProvider::new(
        config,
        Some(Arc::new(TestSecretResolver {
            secret: secret.to_string(),
        })),
    )
    .unwrap()
}

fn openai_responses_provider(base_url: String, secret: &str) -> OpenAiResponsesProvider {
    let reference = SecretReference::new("secret://godmode/test-openai").unwrap();
    let mut config = OpenAiResponsesConfig::openai(reference, "test");
    config.account.base_url = base_url;
    config.http = fast_http();
    OpenAiResponsesProvider::new(
        config,
        Some(Arc::new(TestSecretResolver {
            secret: secret.to_string(),
        })),
    )
    .unwrap()
}

fn anthropic_provider(base_url: String, secret: &str) -> AnthropicProvider {
    let reference = SecretReference::new("secret://godmode/test-anthropic").unwrap();
    let mut config = AnthropicConfig::anthropic(reference, "test");
    config.account.base_url = base_url;
    config.http = fast_http();
    AnthropicProvider::new(
        config,
        Some(Arc::new(TestSecretResolver {
            secret: secret.to_string(),
        })),
    )
    .unwrap()
}

#[tokio::test]
async fn openai_compatible_mock_sse_server_streams_usage_cost_and_schema_valid_events() {
    let sse = concat!(
        "data: {\"id\":\"chatcmpl-test\",\"model\":\"test-model\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"index\":0,\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"chatcmpl-test\",\"choices\":[{\"delta\":{\"content\":\"lo\"},\"index\":0,\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"id\":\"chatcmpl-test\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12,\"cost\":0.000004}}\n\n",
        "data: [DONE]\n\n",
    );
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/chat/completions",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: sse.to_string(),
        hold_open: false,
    }]);
    let secret = "test-secret-123";
    let provider = openai_provider(format!("{}/v1", server.base_url), secret);
    let events = collect_events(
        provider
            .stream_completion(stream_request("test-model"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    let types = events
        .iter()
        .map(|event| event.event_type)
        .collect::<Vec<_>>();
    let lifecycle = types
        .iter()
        .position(|kind| *kind == godmode_types::ProviderStreamEventType::Lifecycle)
        .unwrap();
    let start = types
        .iter()
        .position(|kind| *kind == godmode_types::ProviderStreamEventType::MessageStart)
        .unwrap();
    let delta = types
        .iter()
        .position(|kind| *kind == godmode_types::ProviderStreamEventType::MessageDelta)
        .unwrap();
    let usage_position = types
        .iter()
        .position(|kind| *kind == godmode_types::ProviderStreamEventType::UsageUpdate)
        .unwrap();
    let completed = types
        .iter()
        .position(|kind| *kind == godmode_types::ProviderStreamEventType::Completed)
        .unwrap();
    assert!(
        lifecycle < start && start < delta && delta < usage_position && usage_position < completed
    );
    let usage = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
            _ => None,
        })
        .unwrap();
    assert_eq!(usage.tokens.as_ref().unwrap().input, Some(10));
    let cost = usage.cost.as_ref().unwrap();
    assert_eq!(cost.cost_micro_usd, Some(4));
    assert_eq!(cost.cost_status, CostStatus::Reported);
    assert_eq!(cost.basis, StreamCostBasis::ProviderReturnedExactCost);
    let requests = server.requests.lock().unwrap();
    assert!(requests.iter().any(|request| request
        .contains("authorization: Bearer test-secret-123")
        || request.contains("authorization: bearer test-secret-123")));
}

#[tokio::test]
async fn openai_compatible_stream_cancellation_emits_cancelled_terminal_event() {
    let initial = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"slow\"},\"index\":0}]}\n\n";
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/chat/completions",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: initial.to_string(),
        hold_open: true,
    }]);
    let provider = openai_provider(format!("{}/v1", server.base_url), "test-secret-123");
    let cancel = test_cancellation();
    let mut stream = provider
        .stream_completion(stream_request("test-model"), cancel.clone())
        .await
        .unwrap();
    let mut saw_delta = false;
    let mut saw_cancelled = false;
    while let Some(event) = stream.next().await {
        let event = event.unwrap();
        if matches!(event.payload, ProviderStreamPayload::MessageDelta(_)) && !saw_delta {
            saw_delta = true;
            cancel.cancel(CancellationReason::UserCancel);
        }
        if matches!(
            event.payload,
            ProviderStreamPayload::Cancelled(ref payload)
                if payload.reason == CancellationReason::UserCancel
        ) {
            saw_cancelled = true;
        }
    }
    assert!(saw_delta);
    assert!(saw_cancelled);
    assert_eq!(cancel.state(), CancellationTokenState::Cancelled);
}

#[tokio::test]
async fn openai_compatible_malformed_sse_is_terminal_protocol_error() {
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/chat/completions",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: "data: {not-json\n\n".to_string(),
        hold_open: false,
    }]);
    let provider = openai_provider(format!("{}/v1", server.base_url), "test-secret-123");
    let events = collect_events(
        provider
            .stream_completion(stream_request("test-model"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "malformed-stream");
    assert!(!error.retryable);
}

#[tokio::test]
async fn openai_compatible_eof_before_done_is_stream_interruption_not_completion() {
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/chat/completions",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: concat!(
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"partial\"},\"index\":0}]}",
            "\n\n",
        )
        .to_string(),
        hold_open: false,
    }]);
    let provider = openai_provider(format!("{}/v1", server.base_url), "test-secret-123");
    let events = collect_events(
        provider
            .stream_completion(stream_request("test-model"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        event.payload,
        ProviderStreamPayload::Lifecycle(godmode_types::LifecyclePayload {
            state: godmode_types::StreamLifecycleState::Interrupted,
            ..
        })
    )));
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "stream-interrupted");
    assert!(!error.retryable);
}

#[tokio::test]
async fn openai_compatible_rate_limit_is_mapped_redacted_and_retry_classified() {
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/chat/completions",
        status: 429,
        headers: vec![
            ("content-type".to_string(), "application/json".to_string()),
            ("retry-after".to_string(), "2".to_string()),
        ],
        body:
            "{\"error\":{\"message\":\"rate limited; echo Authorization: Bearer test-secret-123\"}}"
                .to_string(),
        hold_open: false,
    }]);
    let provider = openai_provider(format!("{}/v1", server.base_url), "test-secret-123");
    let events = collect_events(
        provider
            .stream_completion(stream_request("test-model"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        event.payload,
        ProviderStreamPayload::RateLimitUpdate(godmode_types::RateLimitUpdatePayload {
            retry_after_ms: Some(2000),
            ..
        })
    )));
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "rate-limited");
    assert!(error.retryable);
    assert_eq!(error.retry_after_ms, Some(2000));
    assert!(!error.message.contains("test-secret-123"));
    assert!(error.message.contains("[redacted]"));
    assert!(!godmode_providers::ProviderError::QuotaExhausted {
        retry_after_ms: None,
        message: "test".to_string(),
    }
    .retryable());
}

#[tokio::test]
async fn ollama_mock_server_lists_models_and_streams_zero_vendor_cost() {
    let tags = "{\"models\":[{\"name\":\"test:latest\",\"model\":\"test:latest\",\"size\":1234,\"modified_at\":\"2026-11-26T00:00:00Z\",\"capabilities\":[\"tools\",\"thinking\"],\"details\":{\"parameter_size\":\"1B\"}}]}";
    let ndjson = concat!(
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n",
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"lo\"},\"done\":false}\n",
        "{\"model\":\"test:latest\",\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":9,\"eval_count\":3}\n",
    );
    let server = start_server(vec![
        Route {
            method: "GET",
            path: "/api/tags",
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: tags.to_string(),
            hold_open: false,
        },
        Route {
            method: "POST",
            path: "/api/chat",
            status: 200,
            headers: vec![(
                "content-type".to_string(),
                "application/x-ndjson".to_string(),
            )],
            body: ndjson.to_string(),
            hold_open: false,
        },
    ]);
    let mut config = fast_http();
    config.event_channel_capacity = 16;
    let provider = OllamaProvider::new(&server.base_url, config).unwrap();
    let health = provider.health().await;
    assert_eq!(health.status, godmode_types::ProviderHealthStatus::Healthy);
    assert_eq!(health.model_count, Some(1));
    let models = provider.list_models().await.unwrap();
    assert_eq!(models[0].model_id, "test:latest");
    assert!(models[0].tools.is_known_enabled());

    let events = collect_events(
        provider
            .stream_completion(stream_request("test:latest"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    let usage = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::UsageUpdate(payload) => Some(&payload.usage),
            _ => None,
        })
        .unwrap();
    assert_eq!(usage.tokens.as_ref().unwrap().input, Some(9));
    let cost = usage.cost.as_ref().unwrap();
    assert_eq!(cost.cost_micro_usd, Some(0));
    assert_eq!(cost.cost_status, CostStatus::Reported);
    assert_eq!(cost.basis, StreamCostBasis::LocalNoVendorCharge);
    assert_eq!(
        cost.pricing_version.as_deref(),
        Some(godmode_types::LOCAL_NO_VENDOR_CHARGE_PRICING_VERSION)
    );
}

#[tokio::test]
async fn openai_responses_mock_sse_server_streams_text_reasoning_tools_usage_and_schema_valid_events(
) {
    let sse = r#"event: response.created
data: {"type":"response.created","response":{"model":"gpt-test"}}

event: response.reasoning_text.delta
data: {"type":"response.reasoning_text.delta","delta":"think"}

event: response.output_text.delta
data: {"type":"response.output_text.delta","delta":"hello"}

event: response.output_item.added
data: {"type":"response.output_item.added","item":{"type":"function_call","id":"fc1","call_id":"call1","name":"lookup","arguments":""}}

event: response.function_call_arguments.delta
data: {"type":"response.function_call_arguments.delta","item_id":"fc1","delta":"{\"city\":"}

event: response.function_call_arguments.done
data: {"type":"response.function_call_arguments.done","item_id":"fc1","arguments":"{\"city\":\"Paris\"}"}

event: response.completed
data: {"type":"response.completed","response":{"model":"gpt-test","usage":{"input_tokens":10,"output_tokens":4,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":2}}}}

"#;
    let server = start_server(vec![
        Route {
            method: "GET",
            path: "/v1/models",
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: r#"{"data":[{"id":"gpt-test"}]}"#.to_string(),
            hold_open: false,
        },
        Route {
            method: "POST",
            path: "/v1/responses",
            status: 200,
            headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
            body: sse.to_string(),
            hold_open: false,
        },
    ]);
    let secret = "openai-test-secret-123";
    let provider = openai_responses_provider(format!("{}/v1", server.base_url), secret);
    let models = provider.list_models().await.unwrap();
    assert_eq!(models[0].model_id, "gpt-test");
    let events = collect_events(
        provider
            .stream_completion(stream_request("gpt-test"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ReasoningDelta(payload) if payload.text == "think"
    )));
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ToolCallStart(payload) if payload.tool_call_id == "call1" && payload.tool_name == "lookup"
    )));
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ToolCallDelta(godmode_types::ToolCallDeltaPayload::Arguments { tool_call_id, arguments_delta })
            if tool_call_id == "call1" && arguments_delta == "{\"city\":"
    )));
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ToolCallEnd(godmode_types::ToolCallEndPayload::Ready { tool_call_id, arguments })
            if tool_call_id == "call1" && arguments["city"] == "Paris"
    )));
    let completed = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Completed(payload) => Some(payload),
            _ => None,
        })
        .unwrap();
    let tokens = completed
        .usage
        .as_ref()
        .and_then(|usage| usage.tokens.as_ref())
        .unwrap();
    assert_eq!(tokens.input, Some(10));
    assert_eq!(tokens.cached_input, Some(3));
    assert_eq!(tokens.reasoning_output, Some(2));
    let requests = server.requests.lock().unwrap();
    assert!(requests.iter().any(|request| request
        .contains("authorization: Bearer openai-test-secret-123")
        || request.contains("authorization: bearer openai-test-secret-123")));
}

#[tokio::test]
async fn openai_responses_eof_before_completed_is_interruption_not_success() {
    let sse = r#"event: response.output_text.delta
data: {"type":"response.output_text.delta","delta":"partial"}

"#;
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/responses",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: sse.to_string(),
        hold_open: false,
    }]);
    let provider =
        openai_responses_provider(format!("{}/v1", server.base_url), "openai-test-secret-123");
    let events = collect_events(
        provider
            .stream_completion(stream_request("gpt-test"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        event.payload,
        ProviderStreamPayload::Lifecycle(godmode_types::LifecyclePayload {
            state: godmode_types::StreamLifecycleState::Interrupted,
            ..
        })
    )));
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "stream-interrupted");
}

#[tokio::test]
async fn anthropic_mock_sse_server_streams_text_thinking_tools_cache_usage_and_schema_valid_events()
{
    let sse = r#"event: message_start
data: {"type":"message_start","message":{"model":"claude-test","usage":{"input_tokens":20,"cache_read_input_tokens":7,"cache_creation_input_tokens":5,"output_tokens":1}}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"think"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"hello"}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Paris\"}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9,"output_tokens_details":{"thinking_tokens":4}}}

event: message_stop
data: {"type":"message_stop"}

"#;
    let server = start_server(vec![
        Route {
            method: "GET",
            path: "/v1/models",
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: r#"{"data":[{"id":"claude-test","display_name":"Claude Test"}]}"#.to_string(),
            hold_open: false,
        },
        Route {
            method: "POST",
            path: "/v1/messages",
            status: 200,
            headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
            body: sse.to_string(),
            hold_open: false,
        },
    ]);
    let secret = concat!("anthr", "opic-test-secret-123");
    let provider = anthropic_provider(format!("{}/v1", server.base_url), secret);
    let models = provider.list_models().await.unwrap();
    assert_eq!(models[0].model_id, "claude-test");
    let events = collect_events(
        provider
            .stream_completion(stream_request("claude-test"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ReasoningDelta(payload)
            if payload.text == "think" && payload.visibility == Some(godmode_types::ReasoningVisibility::Visible)
    )));
    assert!(events.iter().any(|event| matches!(
        &event.payload,
        ProviderStreamPayload::ToolCallEnd(godmode_types::ToolCallEndPayload::Ready { tool_call_id, arguments })
            if tool_call_id == "toolu_1" && arguments["city"] == "Paris"
    )));
    let completed = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Completed(payload) => Some(payload),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        completed.finish_reason,
        godmode_types::CompletedFinishReason::ToolUse
    );
    let tokens = completed
        .usage
        .as_ref()
        .and_then(|usage| usage.tokens.as_ref())
        .unwrap();
    assert_eq!(tokens.input, Some(32));
    assert_eq!(tokens.output, Some(9));
    assert_eq!(tokens.cached_input, Some(7));
    assert_eq!(tokens.cache_write, Some(5));
    assert_eq!(tokens.reasoning_output, Some(4));
    let requests = server.requests.lock().unwrap();
    assert!(requests.iter().any(|request| {
        (request.contains(concat!("x-api", "-key: anthropic-test-secret-123")) // gitleaks:allow (fake test key)
            || request.contains("x-api-key: Anthropic-test-secret-123")) // gitleaks:allow (fake test key)
            && request.contains("anthropic-version: 2023-06-01")
    }));
}

#[tokio::test]
async fn anthropic_malformed_sse_is_terminal_protocol_error() {
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/messages",
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        body: "event: content_block_delta\ndata: {not-json\n\n".to_string(),
        hold_open: false,
    }]);
    let provider = anthropic_provider(
        format!("{}/v1", server.base_url),
        concat!("anthr", "opic-test-secret-123"),
    );
    let events = collect_events(
        provider
            .stream_completion(stream_request("claude-test"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "malformed-stream");
    assert!(!error.retryable);
}

#[tokio::test]
async fn anthropic_rate_limit_is_mapped_redacted_and_retry_classified() {
    let server = start_server(vec![Route {
        method: "POST",
        path: "/v1/messages",
        status: 429,
        headers: vec![
            ("content-type".to_string(), "application/json".to_string()),
            ("retry-after".to_string(), "3".to_string()),
        ],
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"rate limited; key anthropic-test-secret-123\"}}".to_string(),
        hold_open: false,
    }]);
    let provider = anthropic_provider(
        format!("{}/v1", server.base_url),
        concat!("anthr", "opic-test-secret-123"),
    );
    let events = collect_events(
        provider
            .stream_completion(stream_request("claude-test"), test_cancellation())
            .await
            .unwrap(),
    )
    .await;
    validate_provider_events(&events);
    assert!(events.iter().any(|event| matches!(
        event.payload,
        ProviderStreamPayload::RateLimitUpdate(godmode_types::RateLimitUpdatePayload {
            retry_after_ms: Some(3000),
            ..
        })
    )));
    let error = events
        .iter()
        .find_map(|event| match &event.payload {
            ProviderStreamPayload::Error(payload) => Some(&payload.error),
            _ => None,
        })
        .unwrap();
    assert_eq!(error.code, "rate-limited");
    assert!(error.retryable);
    assert_eq!(error.retry_after_ms, Some(3000));
    assert!(!error.message.contains(concat!("anthr", "opic-test-secret-123")));
}
