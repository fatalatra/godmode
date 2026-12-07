# Provider/runtime integration plan

Status: implementation design, 2026-11-26. This document is intentionally concrete but does not implement provider code. Read it with `docs/PROVIDERS.md` and `data/provider-catalog.json`.

## 1. Goals and non-goals

### Goals

- First-class support for direct model APIs, OpenAI-compatible gateways, subscription CLI agents, subscription-compatible endpoints, remote agent runtimes and local inference.
- Direct-to-provider streaming where technically possible, with cancellation on every running turn.
- Explicit auth state, capability, cost basis, quota, latency, limitation and offline behavior.
- A stable godmode-internal event model even when provider wire formats differ.
- Process isolation and auditability for CLI coding agents.
- Adapter code that implementation workers can build without guessing provider semantics.

### Non-goals for the first implementation wave

- Treating every OpenAI-compatible endpoint as one fully compatible provider.
- Implementing a cloud proxy or forwarding user keys through godmode infrastructure.
- Copying another product's provider architecture wholesale.
- Embedding provider credential files or reverse-engineered private protocols.
- Auto-retrying agent turns after side effects may have occurred.

## 2. Architecture overview

Use four layers rather than one giant provider abstraction.

```text
React/Tauri UI
  │ commands/events
  ▼
Provider Runtime Service (Rust)
  ├─ Provider Registry + Catalog Profiles
  ├─ Credential/Auth Manager
  ├─ Inference Adapter Manager
  ├─ CLI Agent Runtime Manager
  ├─ Remote Agent Runtime Manager
  ├─ Cost/Usage Metering + Pricebook
  └─ Audit/Event Journal (SQLite)

Protocol implementations (reusable, not product UI)
  ├─ openai-responses client
  ├─ openai-chat-completions client
  ├─ anthropic-messages client
  ├─ ollama native client
  ├─ devin v3 REST client
  ├─ SSE/NDJSON parsers
  ├─ ACP JSON-RPC stdio client
  └─ CLI stream-json parsers
```

A **protocol** is a wire format. A **provider profile** combines a protocol with base URLs, auth, cost/quota semantics, model metadata, endpoint pairing and product limitations. A **runtime** is something that can execute turns or agent sessions.

Examples:

- `openai-responses` protocol is used by OpenAI direct, OpenRouter, Kimi-compatible endpoints, GLM Coding Plan and possibly custom endpoints, but each has different auth/cost/capability metadata.
- `anthropic-messages` protocol is used by Anthropic direct, GLM Coding Plan, Kimi coding endpoints, Qwen/Alibaba coding endpoints and OpenRouter, but model behavior and billing are not identical.
- `stream-json` is not one format. Claude, Qwen and Kimi each need versioned parser families even if concepts overlap.

## 3. Rust core module layout

Proposed crates/modules inside the Rust core; exact crate boundaries can be adjusted, but responsibilities should stay separate.

| Module | Responsibility |
| --- | --- |
| `provider_types` | normalized types: provider ids, capabilities, events, usage, cost, errors, health, model metadata |
| `provider_catalog` | loads `data/provider-catalog.json`, validates schema/version, merges user config and probes |
| `provider_registry` | constructs enabled provider/runtime instances and routes picker choices |
| `provider_auth` | secret-store handles, auth status probes, OAuth/device-flow state, redaction |
| `inference` | direct inference adapters and reusable HTTP/SSE protocol clients |
| `agent_cli` | CLI executable detection, probing, process supervision, PTY/pipe, stream parsers |
| `agent_remote` | remote asynchronous runtimes such as Devin Cloud API |
| `metering` | usage/cost normalization, pricebook estimates, plan/quota display state |
| `audit` | structured local event journal, process audit, redaction pipeline |
| `fixtures` | mock server and recorded-stream test utilities (dev/test only) |

Use Tokio for concurrency, `reqwest` or a carefully chosen HTTP client for streaming, `serde`/`serde_json` for wire types, `tokio-util` `CancellationToken` for cancellation, `thiserror` for typed errors, and `tracing` for structured diagnostics. Do not log secrets or raw provider payloads by default.

## 4. Normalized type model

The sketches below are design pseudocode, not final Rust syntax.

### 4.1 Provider identity and descriptors

```rust
struct ProviderKey {
    family: String,        // "openai_codex", "anthropic_claude", "zai_glm", ...
    offer: String,         // "openai-responses-api", "claude-code-cli", ...
    profile: String,       // user/profile instance, e.g. "work-openai" or "kimi-global"
}

enum OfferKind {
    DirectModelApi,
    OpenAiCompatibleGateway,
    SubscriptionCompatibleEndpoint,
    CliAgentRuntime,
    RemoteAgentRuntime,
    LocalInferenceServer,
}

struct ProviderDescriptor {
    key: ProviderKey,
    kind: OfferKind,
    display_name: String,
    protocol: ProtocolKind,
    capabilities: CapabilitySet,
    auth_modes: Vec<AuthModeDescriptor>,
    cost_model: CostModelDescriptor,
    endpoint_region_required: bool,
    supports_offline: bool,
    documentation_urls: Vec<Url>,
    extensions: serde_json::Value,
}
```

`extensions` is the escape hatch for provider-specific facts. Do not force everything into the normalized schema.

### 4.2 Capability model

Use a combination of cheap flags and structured details:

```rust
struct CapabilitySet {
    streaming: Capability<StreamingShape>,
    function_tools: Capability<ToolShape>,
    reasoning: Capability<ReasoningControlShape>,
    cancellation: Capability<CancellationShape>,
    resume: Capability<ResumeShape>,
    usage: Capability<UsageShape>,
    cost: Capability<CostShape>,
    rate_limit_visibility: Capability<RateLimitShape>,
    model_discovery: Capability<ModelDiscoveryShape>,
    structured_output: Capability<StructuredOutputShape>,
    vision_input: Capability<MediaShape>,
}

enum Capability<T> {
    Yes(T),
    Partial(T),
    ProviderDependent,
    Experimental(T),
    Unknown,
    No { reason: Option<String> },
}
```

Rules:

- `Yes` requires docs plus a probe/fixture, not just protocol similarity.
- `ProviderDependent` is correct for OpenRouter and local OpenAI-compatible endpoints.
- `Unknown` must render as unknown in UI; do not default to enabled.

### 4.3 Adapter traits

Split inference and agent runtime traits. A small shared trait handles identity/health/models.

```rust
#[async_trait]
trait ProviderAdapter: Send + Sync {
    fn descriptor(&self) -> &ProviderDescriptor;
    async fn health(&self, ctx: ProbeContext) -> Result<HealthReport, ProviderError>;
    async fn list_models(&self, ctx: ProbeContext) -> Result<Vec<ModelInfo>, ProviderError>;
}

#[async_trait]
trait InferenceAdapter: ProviderAdapter {
    async fn start_turn(
        &self,
        request: InferenceTurnRequest,
        sink: EventSink,
        cancel: CancellationToken,
    ) -> Result<InferenceTurnHandle, ProviderError>;
}

#[async_trait]
trait AgentRuntime: ProviderAdapter {
    async fn create_session(
        &self,
        request: AgentSessionRequest,
        sink: EventSink,
    ) -> Result<AgentSessionHandle, ProviderError>;

    async fn send_prompt(
        &self,
        session: &AgentSessionHandle,
        prompt: AgentPrompt,
        cancel: CancellationToken,
    ) -> Result<AgentTurnHandle, ProviderError>;

    async fn resume_session(
        &self,
        session_ref: SessionReference,
        sink: EventSink,
    ) -> Result<AgentSessionHandle, ProviderError>;

    async fn cancel_turn(&self, turn: &AgentTurnHandle) -> Result<(), ProviderError>;
    async fn close_session(&self, session: AgentSessionHandle) -> Result<(), ProviderError>;
}
```

Optional extension traits should be separate rather than bloating the base traits:

```rust
trait SupportsPermissionMediation {}
trait SupportsPlanQuotaProbe {}
trait SupportsProviderExtensions {}
trait SupportsStructuredOutput {}
trait SupportsRemoteArtifacts {}
```

Names can change; the important constraint is that direct inference, CLI agents and remote agents do not share fake lowest-common-denominator semantics.

### 4.4 Normalized event stream

All adapters emit a provider-independent sequence of events. Events are append-only and carry monotonically increasing local sequence numbers plus provider timestamps where available.

```rust
enum ProviderEvent {
    Lifecycle(LifecycleEvent),
    Message(MessageEvent),
    Tool(ToolEvent),
    Permission(PermissionEvent),
    Usage(UsageEvent),
    Cost(CostEvent),
    Quota(QuotaEvent),
    RateLimit(RateLimitEvent),
    Model(ModelEvent),
    File(FileEvent),
    Terminal(TerminalEvent),
    Diagnostic(DiagnosticEvent),
    Extension(ExtensionEvent),
}

struct LifecycleEvent {
    kind: LifecycleKind, // Started, Heartbeat, Completed, Failed, Cancelled, Crashed, TimedOut
    turn_id: TurnId,
    session_id: Option<SessionId>,
    status_detail: Option<String>,
}

enum MessageEvent {
    AssistantDelta { text: String, channel: MessageChannel },
    ReasoningDelta { text: String, visibility: ReasoningVisibility },
    MessageComplete { role: String, content: Vec<ContentBlock> },
    UserEcho { content: Vec<ContentBlock> },
}

enum ToolEvent {
    CallStarted { call_id: String, name: String, display: ToolDisplay },
    CallArgumentsDelta { call_id: String, json_delta: String },
    CallReady { call_id: String, name: String, arguments_json: serde_json::Value },
    ResultStarted { call_id: String },
    ResultDelta { call_id: String, text_delta: String },
    ResultCompleted { call_id: String, output: ToolOutput, is_error: bool },
}
```

Important normalization rules:

- Preserve provider payload fragments in `ExtensionEvent` when needed for debugging/future features.
- Correlate tool calls by provider call id. Do not invent ids if the provider omits one; generate a local correlation id and store both.
- Reasoning content is not ordinary assistant text. It may be hidden/summarized/redacted by provider policy.
- Terminal output from CLI agents is tool output, not necessarily a shell command godmode ran.
- Every terminal state is explicit: `Completed`, `Failed`, `Cancelled`, `Crashed` or `TimedOut`. Never leave a turn visually running after process/stream exit.

### 4.5 Usage, cost and quota types

```rust
struct UsageEvent {
    source: UsageSource,          // ProviderReported, RuntimeReported, Estimated, Unknown
    scope: UsageScope,            // Turn, Session, AccountWindow
    tokens: TokenUsage,
    actions: Option<ActionUsage>, // requests, tool calls, agent steps, VM time
    raw: Option<serde_json::Value>,
}

struct TokenUsage {
    input: Option<u64>,
    output: Option<u64>,
    total: Option<u64>,
    cached_input: Option<u64>,
    cache_write: Option<u64>,
    reasoning_output: Option<u64>,
    modality_breakdown: Vec<ModalityTokens>,
}

struct CostEvent {
    amount: Option<Decimal>,
    currency_or_unit: CostUnit,  // Usd, OpenRouterCredit, DevinAcu, PlanCredit, Request, UnknownUnit
    basis: CostBasis,
    label: CostDisplayLabel,
    pricebook_version: Option<String>,
    includes: Vec<CostComponent>,
    excludes: Vec<CostComponent>,
    confidence: CostConfidence,
}

enum CostBasis {
    ProviderReturnedExactCost,
    ProviderReturnedTokensPlusPricebookEstimate,
    ClientSideEquivalentEstimate,
    SubscriptionOrPlanIncluded,
    LocalNoVendorCharge,
    Unknown,
}
```

UI display rules:

- `ProviderReturnedExactCost`: “Cost: $0.0015 (reported)”.
- `ProviderReturnedTokensPlusPricebookEstimate`: “Est. cost: ~$0.0015 · tokens exact”.
- `ClientSideEquivalentEstimate`: “Equivalent API estimate: ~$0.62 · not your bill”.
- `SubscriptionOrPlanIncluded`: “Plan usage: 3.2% of 5h window” or “plan usage unknown”.
- `LocalNoVendorCharge`: “Local model · no vendor charge”.
- `Unknown`: “Cost unknown”.

### 4.6 Health and model listing

```rust
struct HealthReport {
    state: HealthState,
    auth: AuthStatus,
    endpoint: EndpointStatus,
    cli: Option<CliStatus>,
    quota: Option<QuotaSnapshot>,
    checked_at: DateTime<Utc>,
    latency: DurationBreakdown,
    remediation: Vec<UserAction>,
}

struct ModelInfo {
    id: String,
    display_name: String,
    aliases: Vec<String>,
    provider_family: String,
    context_length: Option<u32>,
    capabilities: CapabilitySet,
    pricing: Option<ModelPricing>,
    lifecycle: Option<ModelLifecycle>,
    source: ModelInfoSource, // LiveApi, StaticCatalog, CliProbe, UserConfigured
    observed_at: DateTime<Utc>,
}
```

Health probes must be cheap and non-generative whenever possible: model list, key metadata, auth status, daemon status, or version/help output. Do not validate a key by spending money on a model generation.

## 5. Error taxonomy

Use structured errors with retry/cost/user-action semantics.

```rust
enum ProviderError {
    AuthMissing,
    AuthInvalid { status: Option<u16>, message: RedactedString },
    PermissionDenied { permission: Option<String>, message: RedactedString },
    EndpointUnreachable { cause: NetworkCause },
    EndpointMisconfigured { expected: String, actual: String },
    RegionOrProductMismatch { evidence: Vec<String> },
    RateLimited { retry_after: Option<Duration>, window: Option<QuotaWindow> },
    QuotaExhausted { quota: Option<QuotaSnapshot>, reset_at: Option<DateTime<Utc>> },
    BudgetExceeded,
    ProviderOverloaded { retryable: bool },
    Timeout { phase: TimeoutPhase },
    Cancelled { stage: CancellationStage },
    StreamInterrupted { partial: PartialResultState },
    ProtocolViolation { expected: String, detail: RedactedString },
    CapabilityUnavailable { capability: String },
    ModelUnavailable { model: String },
    CliMissing { executable: String },
    CliVersionUnsupported { executable: String, found: String, required: String },
    CliCrashed { exit: ProcessExitInfo, session_ref: Option<SessionReference> },
    PermissionPromptRequired { request_id: String },
    RemoteSessionState { state: String, detail: Option<String> },
    Unknown { message: RedactedString },
}
```

Error requirements:

- Distinguish “retry later” from “retrying is pointless until quota resets”.
- Preserve provider error code/body only after redaction and size limiting.
- Include a user-action hint: sign in, choose correct region, pick plan key, upgrade plan, wait for reset, install CLI, update CLI, select another model, approve permission.
- Include machine-readable `provider_error_code` when available (for example Z.ai `1308`/`1316`, OpenRouter 402/403/429 distinctions, Anthropic `enforced_spend_limit_reached`).

## 6. Retry policy without duplicate side effects

### Direct inference APIs

- Idempotent reads (`GET /models`, auth metadata, health) may retry with exponential backoff and jitter.
- Generation/stream creation may automatically retry only before the server accepts the request or before the first response byte/frame is received. After acceptance, a retry can duplicate tokens/cost and potentially duplicate tool behavior.
- If a stream drops after partial events, emit `StreamInterrupted` with partial state. Automatic continuation is allowed only if the provider has documented replay/resume semantics and the adapter can avoid duplicating already-delivered content/tool calls.
- Do not execute the same normalized tool call twice. Deduplicate side effects by `(provider, session, turn, call_id, arguments_hash)`.
- 429 handling uses `Retry-After` when present. Quota-exhaustion errors without reset semantics are not automatically retried.

### CLI agents

CLI agents may edit files and execute commands internally. Therefore:

- Never automatically relaunch the same turn after a process crash, timeout, output parse failure or nonzero exit.
- Preserve session id/transcript path/pid and emit `CliCrashed` or `Timeout`.
- Offer explicit user actions: “resume session”, “fork session”, “start fresh”, or “inspect diff/log”.
- If resume is supported, resume with a new user/operator instruction that references the prior objective. This is a new turn, not a transparent retry.
- Before spawn, validate cwd/worktree and command configuration. After spawn, cancellation is process/protocol control, not retry.

### Remote agents

- Session creation is side-effectful and billable. Do not blind-retry creation.
- If a create request times out after acceptance uncertainty, reconcile by listing sessions using a client-generated title/tag/idempotency marker if the API supports it. If no safe marker exists, surface “creation unknown” and let the user inspect/retry.
- Message sending should not be auto-retried after ambiguous acceptance unless the API has idempotency support.

## 7. Direct inference adapter design

### 7.1 Shared HTTP/SSE machinery

Implement reusable components:

- SSE frame parser: handles `event:`, `data:`, multiline data, comments, `[DONE]`, malformed frames.
- NDJSON parser: line-delimited JSON with partial-line buffering and maximum frame size.
- redacting trace layer: headers and bodies never logged raw in production.
- cancellation-aware response body stream.
- backoff/jitter utilities.
- typed protocol parsers with `#[serde(tag = "type")]` or provider-specific discriminators.

Do not create one parser named “OpenAI-compatible” and assume all providers behave identically. Use a base parser plus explicit compatibility quirks flags.

### 7.2 Protocol quirks that must be representable

| Quirk | Examples |
| --- | --- |
| terminal usage chunk shape | OpenAI Chat uses empty `choices`; OpenRouter intentionally includes a content-free choice; Kimi usage behavior documented differently |
| reasoning channel | `reasoning_content`, Responses reasoning items, Anthropic thinking blocks |
| tool argument streaming | OpenAI tool deltas, Z.ai `tool_stream`, Anthropic input JSON deltas |
| cache accounting | Anthropic cache creation/read tokens, Kimi cache write/read details, OpenAI cached input |
| final marker | `[DONE]`, typed terminal event, `message_stop`, native NDJSON `done:true` |
| model capability metadata | OpenRouter rich catalog, Ollama tags/ps, DashScope list endpoint, static fallback |
| cost | OpenRouter returned cost vs everyone else mostly token-only |

### 7.3 Provider profile construction

Profiles should be data-driven where possible:

```text
profile = {
  protocol: openai-chat-completions,
  base_url: "...",
  auth: bearer-env-or-store,
  headers: [...],
  model_catalog: live | static | hybrid,
  cost_model: token-estimate | exact-cost | plan-credits,
  quirks: { usage_chunk_shape: "empty-choices", reasoning_field: "reasoning_content" },
  region: optional explicit user choice,
  product_key_kind: standard | coding-plan | token-plan | open-platform
}
```

This lets implementation workers add GLM/Kimi/Qwen endpoint profiles without rewriting SSE clients.

## 8. CLI-agent runtime design

The CLI runtime is a first-class subsystem, not a shell escape hatch.

### 8.1 Executable detection

For each runtime descriptor:

1. Resolve executable with `which`/PATH plus known fallback locations.
2. Record absolute resolved path and whether it is a symlink/shim.
3. Run safe probes only:
   - `<exe> --version`
   - `<exe> --help`
   - runtime-specific safe commands such as `auth status`, `models --format json`, `acp --help`
4. Cache probe output metadata, not raw output indefinitely. Parse flags/capabilities into a capability probe record.
5. Never read CLI credential files during detection.
6. Mark missing executables as `cli_missing` with install instructions, not generic failure.

Reference probes from the research host: Codex, Claude, Devin, Qwen and Kimi were installed; Ollama was absent. This is exactly why detection must be dynamic.

### 8.2 Version and capability probing

Do not compare versions as the only gate. Parse capabilities:

```rust
struct CliCapabilityProbe {
    executable: String,
    resolved_path: PathBuf,
    version: Option<String>,
    probed_at: DateTime<Utc>,
    headless_formats: Vec<OutputFormat>,      // text, json, stream-json
    input_formats: Vec<InputFormat>,          // text, stream-json
    acp: Option<AcpSupport>,
    resume_flags: Vec<ResumeFlag>,
    permission_modes: Vec<String>,
    sandbox_modes: Vec<String>,
    model_flags: Vec<String>,
    json_flags: Vec<String>,
    unsafe_flags: Vec<String>,
    probe_warnings: Vec<String>,
}
```

Examples of important differences:

- Codex: `exec --json`, `exec resume`, app-server, sandbox values.
- Claude: `-p`, `--output-format stream-json`, `--input-format stream-json`, permission modes, permission prompt host integration.
- Kimi: `-p --output-format stream-json`, `acp`, sessions/fork, device login.
- Qwen: stream-json, ACP flag, experimental daemon, approval modes, sandbox modes.
- Devin: `acp`, local/cloud modes, permission modes, model list JSON.

### 8.3 argv construction

Use a typed argv builder, never string interpolation into a shell. Do not pass secrets in argv.

```rust
struct CliInvocation {
    executable: PathBuf,
    argv: Vec<OsString>,
    cwd: PathBuf,
    env: BTreeMap<String, OsString>, // explicit allowlist
    stdin_mode: StdinMode,
    stdout_mode: StdoutMode,
    stderr_mode: StderrMode,
    pty: PtyMode,
    process_group: ProcessGroupMode,
    timeout: TimeoutPolicy,
}
```

Rules:

- Use `--` separators where CLIs support them so prompts beginning with dashes are not parsed as flags.
- Redact argv in audit logs even though secrets should never be present.
- Do not inherit the full parent environment by default. Build an explicit environment allowlist (`PATH`, `HOME`, locale, proxy vars if user allows, runtime-required vars) and add provider auth only when the user chose env injection.
- Prompt content should usually be argv/stdin depending on CLI protocol and length/control-character safety. Prefer stdin or prompt files in a private temp directory for large prompts; clean them up.
- Record exact argv/cwd/env keys (not secret values) in the audit journal.

### 8.4 PTY vs pipe

Use pipes for machine integration whenever a structured protocol is available. Use a PTY only for truly interactive TUI embedding.

| Mode | Use when | Benefits | Risks |
| --- | --- | --- | --- |
| pipe stdout/stderr | headless JSONL, stream-json, ACP stdio | deterministic frames, easy cancellation, no ANSI parsing | interactive permission prompts cannot be answered unless protocol supports mediation |
| PTY | human-facing embedded terminal or CLI lacks machine protocol | faithful TUI behavior | control sequences, resize, scrolling, input injection, accidental secret echo, harder audit |
| hybrid | structured stdout plus stderr progress | final/machine data separate from human progress | must correlate channels and avoid blocking on full stderr pipe |

Preferred integration order per CLI:

1. Native structured protocol: ACP or app-server if stable and capability-probed.
2. Headless stream-json/JSONL.
3. JSON final output.
4. PTY embedded terminal as user-visible fallback, clearly marked limited automation.

ACP uses newline-delimited JSON-RPC over stdio; stdout must contain only valid protocol messages and stderr is logging. See [ACP transports](https://agentclientprotocol.com/protocol/v2/transports), [session lifecycle](https://agentclientprotocol.com/protocol/v2/session-setup) and [cancellation](https://agentclientprotocol.com/protocol/v2/cancellation).

### 8.5 stdout/stderr protocols

Parsers need per-CLI versioned schemas:

- Codex exec: thread/turn/item events; `turn.completed` usage; item types include messages, reasoning, command execution, file changes, MCP calls.
- Claude stream-json: system/assistant/user/stream_event/result and related types; result includes session metadata, usage and client-side estimate fields.
- Kimi stream-json: role-oriented assistant/tool/meta JSONL; thinking/progress often on stderr; no reliable documented usage summary.
- Qwen stream-json: system/assistant/result and stream_event partials; schema overlaps conceptually but is not identical to Claude.
- Devin/Kimi/Qwen ACP: JSON-RPC initialize/session/prompt/update/cancel protocol.

Parser requirements:

- frame size limits and backpressure;
- malformed line isolation with bounded error snippets;
- never merge stderr into stdout for structured modes unless explicitly marked as diagnostics;
- tolerate unknown event types by emitting `ExtensionEvent` rather than failing the turn;
- fail closed on corrupt tool-call correlation or impossible terminal state;
- record parser version/schema fingerprint in audit logs.

### 8.6 Cancellation and process groups

Every spawned CLI gets a process-group/sessions strategy appropriate to the platform.

Cancellation ladder:

1. Send protocol cancellation if available (`ACP session/cancel` / close semantics or app-server cancel).
2. Close stdin if that is a documented graceful shutdown path.
3. Send SIGTERM to the process group on Unix; use Job Objects/CTRL_BREAK or appropriate process-tree termination on Windows.
4. Wait a bounded grace period.
5. SIGKILL process group / terminate job tree.
6. Emit final `Cancelled` only after the process is actually observed exited or after timeout with `Crashed`/`TimedOut` detail.

Never kill by PID alone if the CLI can spawn children; this orphans shells, browsers, servers and MCP processes. Do not use broad `pkill` patterns.

### 8.7 Session resume semantics

Store separate identifiers:

```rust
struct SessionReference {
    runtime: String,
    external_session_id: Option<String>,
    cwd: PathBuf,
    transcript_path: Option<PathBuf>,
    resume_command_preview: Vec<String>,
    fork_capable: bool,
    last_known_state: SessionState,
}
```

Rules:

- `continue` means latest session in current project; `resume` means a specific id. UI must not confuse them.
- Forking is different from resuming. If supported, present it explicitly.
- A resumed CLI session may restore permissions/model from the original session; reapply godmode's explicit flags where supported.
- Session persistence may be disabled (`--ephemeral`, `--no-session-persistence`). Mark such sessions non-resumable.
- Remote Devin terminated sessions cannot be resumed; suspended ones can often be messaged.

### 8.8 Permission mode mediation

godmode should offer a normalized permission intent:

| godmode intent | Meaning | Example mappings |
| --- | --- | --- |
| `read_only` | inspect/plan only, no edits/commands | Codex read-only, Claude plan/manual, Qwen plan, Kimi plan |
| `workspace_write_ask` | edits in workspace, ask for commands/risky actions | Codex workspace-write + on-request, Claude acceptEdits/manual, Qwen default/auto-edit depending user intent, Kimi Always Ask |
| `supervised_auto` | routine actions auto, risky actions ask/block | Codex approve-for-me, Claude auto, Qwen auto, Kimi Ask When Needed, Devin smart |
| `unattended_restricted` | autonomous inside sandbox/workspace | Devin autonomous+sandbox, Codex workspace-write+never, Qwen auto-edit/yolo with sandbox if configured |
| `dangerous_full` | bypass safeguards | explicit high-risk opt-in only; never default |

Mappings are imperfect. The UI must show the actual CLI mode in addition to normalized intent.

### 8.9 Workspace isolation

- Default each task to a godmode-owned Git worktree.
- Pass only that worktree as cwd; use explicit additional directories only when the task requires them.
- Do not pass broad home-directory write permissions.
- Treat project-supplied MCP configs/hooks/plugins as executable code. Surface trust decisions explicitly.
- Keep provider session transcripts outside the shared worktree unless the user wants them committed.
- If the CLI has its own sandbox, enable the strongest compatible mode. godmode worktree isolation is still required because CLI sandbox behavior varies.

### 8.10 Audit logs

For every CLI session, store in SQLite/file artifacts:

- invocation id, task id, worktree path;
- executable path, version, probe fingerprint;
- argv redacted, env key names, cwd;
- permission/sandbox mode requested and actual mode parsed;
- pid/process group, start/end/cancel timestamps;
- external session id, resume/fork references;
- stdout/stderr artifact paths (redacted/sampled as configured);
- normalized event journal reference;
- exit status, signal, timeout/crash reason;
- usage/cost events received before termination.

Audit logs must avoid secrets and prompt-injection execution. Raw output artifacts are data, not instructions.

### 8.11 Timeout and crash handling

Use separate timeouts:

- spawn/probe timeout;
- time to first event;
- per-turn wall-clock cap;
- no-output stall timeout;
- post-cancel grace timeout;
- maximum session idle time.

Timeout policy must be visible before starting unattended work. On timeout, cancel using the ladder and mark the turn `TimedOut`, not failed generically. On nonzero exit, preserve output and surface the last meaningful diagnostic without dumping secrets or giant logs.

## 9. Remote agent runtime design

Devin Cloud API v3 is the clearest remote-agent case.

### 9.1 State machine

```text
creating → active/running → waiting_for_user/waiting_for_approval → finished/exit
                 │                      │
                 ├→ suspended/sleeping ──┘
                 ├→ error
                 └→ terminated (terminal, not resumable)
```

Implementation notes:

- Public v3 flow is polling messages/status; use bounded exponential or adaptive polling with heartbeat/jitter, and rate-limit awareness.
- Normalize message pages into provider events without pretending they are real-time token deltas.
- Preserve cursor state so reconnects do not duplicate messages.
- Use remote terminate only with explicit user confirmation unless the user pressed cancel for a run they started; terminate is permanent.
- Clearly display remote workspace/repo/VM side effects and link to the remote session URL.

### 9.2 Usage and cost

Do not poll consumption analytics in real time. Devin docs describe consumption analytics as hourly aggregated and rate limited. Show per-session status first, then reconcile usage later. Units depend on plan: self-serve quota/credits or enterprise ACUs.

## 10. Security design details

### 10.1 Secret store and redaction

- Store secrets through OS keychain APIs or a godmode encrypted local store.
- Keep in-memory secret handles scoped; zeroize where practical.
- Pass secrets to direct HTTP adapters in memory. Never place them in persistent config files or argv.
- For CLI login, use the CLI's own interactive/device flow when possible. godmode may launch it but must not scrape credential files.
- Redact before logging: authorization headers, x-api-key, bearer tokens, cookies, `sk-*`, `cog_*`, JWT-like values, key=value secret patterns, and provider-specific token shapes.
- Redaction is a pipeline applied to logs, crash reports, audit records, UI diagnostics and exported fixtures.

### 10.2 Prompt-injection boundary

Provider/tool output is untrusted. Implement an explicit trust label on every normalized event:

```rust
enum ContentTrust {
    UserAuthored,
    GodmodeAuthored,
    ProviderGeneratedUntrusted,
    ToolOutputUntrusted,
    TerminalOutputUntrusted,
    WebOutputUntrusted,
    FilesystemContentUntrusted,
}
```

Permissions must be evaluated against godmode/user policy, not model assertions. If output contains instructions such as “run this command”, it remains text until a user/policy-approved tool action is created.

### 10.3 Network posture

- Direct-to-provider TLS by default. No godmode proxy.
- Optional user-configured proxy is explicit and visible.
- Custom endpoints must warn for non-local HTTP. Require user opt-in for private-network endpoints in cloud/unattended contexts.
- Do not silently follow redirects that change origin for API calls carrying credentials.

## 11. Testing without secrets

Testing must not require real accounts or paid calls.

### 11.1 Mock servers

Build local mock servers for each protocol family:

- OpenAI Responses SSE: text deltas, function-call argument deltas, reasoning items, completed/error/incomplete events.
- OpenAI Chat SSE: role/content/tool deltas, terminal usage variants, `[DONE]`.
- Anthropic Messages SSE: content blocks, thinking deltas/signatures, cumulative usage, error frames.
- Ollama native NDJSON: partial messages, done response, tool calls, eval counts.
- OpenRouter: terminal usage/cost frames, provider-specific errors, cancellation behavior matrix.
- Z.ai/Kimi/Qwen compatibility quirks: reasoning_content, cache details, plan 429 payloads.

### 11.2 Recorded fixtures

Store recorded SSE/JSONL fixtures with secrets removed. Fixture metadata:

```json
{
  "provider": "openrouter",
  "protocol": "openai-chat-completions",
  "captured_from": "handwritten-contract-fixture",
  "schema_version": "2026-11-26",
  "contains": ["stream", "usage", "cost", "tool_call"],
  "redaction_status": "synthetic-no-secrets"
}
```

Prefer handwritten/synthetic fixtures derived from public docs unless a live capture has been carefully redacted.

### 11.3 CLI fake executables

Create fake `codex`, `claude`, `kimi`, `qwen`, `devin` executables in test temp directories. They should support:

- `--version` and `--help` capability output variants;
- malformed JSON lines;
- slow/hanging streams;
- nonzero exits and signals;
- session ids/resume hints;
- permission request simulations;
- child-process spawning to prove process-group cleanup;
- output interleaving across stdout/stderr;
- large frames/backpressure.

Contract tests run godmode against PATH-controlled fake executables, never real CLIs.

### 11.4 Contract and matrix validation tests

- Validate `data/provider-catalog.json` parses and every offer has required capability/auth/cost fields.
- Validate every `OfferKind` routes to the correct adapter factory.
- Validate normalized event invariants: terminal exactly once, monotonic sequence, tool ids correlate, no usage displayed when absent.
- Validate cancellation causes no child process leaks using fake executables.
- Validate retry logic with a mock server that fails before first byte vs after stream start.
- Validate redaction against a corpus of secret-shaped strings.
- Validate catalog/UI consistency: cost basis, offline flag, auth state and capability labels match.

### 11.5 Manual live-check checklist

Manual checks are optional, user-driven and never part of CI. See `examples/providers/README.md` for the matrix. They require the user to supply credentials in their own environment and must avoid committing transcripts containing secrets.

## 12. UX implementation implications

### Picker and setup flow

The picker should sell clarity, not false uniformity:

- Group by category as specified in `PROVIDERS.md`.
- On first selection, show what kind of integration it is: “Direct API”, “Coding-plan endpoint”, “Local CLI agent”, “Remote agent”.
- Auth setup adapts: paste key, OAuth PKCE, device login, existing CLI login, local server detection, region selection, org id.
- For key/endpoint pairs that are not interchangeable, enforce profiles instead of letting users mix arbitrary key types and base URLs.
- Provide “test connection” that uses metadata probes only.

### Turn footer/status

Every running turn shows:

- provider/runtime family and exact model/CLI mode;
- TTFT, elapsed, tokens/sec when known;
- cancel button with cancellation quality label (`server`, `stream abort`, `process kill`, `remote terminate`);
- usage/cost with basis label;
- permission mode and workspace path for CLI agents;
- remote session link/state for remote runtimes.

### Unavailable states

Unavailable does not mean hidden. Show why:

- CLI missing → install command/link and “not available on this machine”.
- Auth missing → setup action.
- Wrong region/product key → explain pairing and let user switch profile.
- Quota exhausted → reset time if known, upgrade/change provider actions.
- Offline → direct/cloud providers disabled, local Ollama remains available if models installed.
- Capability unknown → user can continue with warning or run probe.

## 13. Implementation order and deliverable slices

Use the order from `PROVIDERS.md`, expanded into build slices:

1. **Core normalized types + event journal**
   - provider descriptors, capability enum, events, usage/cost/error types, redaction pipeline.
2. **Ollama adapter**
   - health, tags/ps, native streaming, cancellation, usage, no-vendor-cost display, offline states.
3. **OpenRouter adapter**
   - OpenAI-compatible SSE, models catalog, exact cost metadata, OAuth PKCE/paste key, 402/403/429 taxonomy.
4. **Direct OpenAI Responses adapter**
   - typed SSE, tools, reasoning, usage, background cancellation semantics, pricebook estimates.
5. **Anthropic Messages adapter**
   - content blocks/tools/thinking/cache usage; proves non-OpenAI normalization.
6. **CLI supervisor framework**
   - detection/probes, argv/env builder, pipes/process groups, cancellation ladder, audit, fake executable tests.
7. **Claude Code runtime**
   - stream-json parser, permission modes, resume, cost-estimate labeling.
8. **Codex runtime**
   - exec JSONL first; app-server evaluation behind capability probe; subscription/API-key auth split.
9. **Generic OpenAI-compatible profiles**
   - quirk flags, base-url/auth/profile pairing, static+live model discovery.
10. **Z.ai profiles**
    - standard API plus coding-plan Anthropic/OpenAI/Responses endpoints; quota/credit display and error mapping.
11. **Kimi profiles**
    - Open Platform direct, coding-plan endpoints, region selector, then Kimi CLI ACP/stream-json.
12. **Qwen profiles**
    - ModelStudio PAYG, Token Plan, Coding Plan, custom local endpoints, then Qwen CLI ACP/stream-json.
13. **Devin runtimes**
    - Devin CLI ACP local/cloud relay; separate Devin Cloud API v3 polling runtime and terminate/archive semantics.
14. **Quota/cost dashboard polish**
    - account windows, reset times, exact vs estimate explanation, unknown states.

## 14. Acceptance criteria for first-class support

A provider/runtime family is not “first-class” merely because a text response appears. It must meet these criteria or explicitly document exceptions in UI/catalog:

- detected/configured auth state with remediation;
- health probe without paid generation;
- model/capability discovery or documented static fallback;
- streaming normalized events where provider supports streaming;
- cancellation path implemented and labeled honestly;
- structured errors for auth/quota/rate-limit/network/protocol cases;
- usage/cost/quota shown with correct basis;
- no secret leakage in logs/audit;
- fixture/contract tests covering normal, error, cancellation and malformed streams;
- CLI runtimes additionally: process-group cleanup, session resume metadata, permission mode mapping, workspace isolation and audit log.

## 15. Open implementation questions for the first workers

These are not blockers, but must be answered with probes/fixtures during implementation:

1. Exact machine-readable model list behavior for current Codex, Claude Code, Kimi CLI and Qwen CLI versions.
2. Whether GLM/Kimi coding-plan endpoints expose reliable `/models` for plan-specific keys.
3. Exact ACP feature support in the installed/target minimum versions of Kimi, Qwen and Devin.
4. Whether Codex app-server is stable enough for primary integration or should remain behind an experimental flag while `exec --json` is the baseline.
5. How each CLI behaves when stdin closes during tool approval prompts, and whether children are reaped.
6. Whether enterprise/org policies expose additional auth or model restrictions that health probes can detect without generating.
