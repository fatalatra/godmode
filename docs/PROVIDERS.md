# Provider and runtime research

Status: research draft, 2026-11-26. This document is implementation guidance, not a claim of current product support. No provider accounts were accessed, no credential files were read, and no paid generation requests were made. Public documentation changes quickly; every adapter must revalidate the cited source before implementation.

`data/provider-catalog.json` is the machine-readable companion catalog. `docs/PROVIDER-INTEGRATION-PLAN.md` turns these facts into the adapter/runtime architecture.

## 1. Provider categories must stay distinct

godmode should present one consistent control plane, but must not pretend these are interchangeable backends.

| Category | Meaning | Examples in scope | Important product consequence |
| --- | --- | --- | --- |
| Direct model provider | First-party model inference API, usually token billed | OpenAI Responses, Anthropic Messages, Moonshot Open Platform, Z.ai standard GLM API, Alibaba ModelStudio Qwen | Lowest-level control: streaming, tools, token usage, model list, cancellation of HTTP stream. Cost is normally estimated from tokens unless the API returns cost. |
| OpenAI-compatible gateway | A router/gateway exposing OpenAI-shaped APIs over many upstreams | OpenRouter; optionally user-configured proxies | Normalize wire shape only. Capabilities, cancellation, cost, latency and upstream errors remain model/provider dependent. |
| Subscription-compatible endpoint | A first-party endpoint gated by a coding plan/subscription rather than ordinary PAYG tokens | GLM Coding Plan, Kimi Code coding endpoints, Qwen Token/Coding Plan endpoints | Display plan quota/credits and endpoint/key mismatches. Do not display fake per-call dollar cost. Keys are often not interchangeable with standard API keys. |
| Subscription CLI agent | A local executable that owns the coding-agent loop, tools, sessions and often permissions | Codex CLI, Claude Code, Kimi Code CLI, Qwen Code CLI, Devin CLI local | Integrate as an agent runtime, not as a raw model endpoint. Structured output varies; process control and audit are as important as text streaming. |
| Remote agent runtime | A service that creates asynchronous agent sessions in cloud infrastructure | Devin Cloud API v3, Devin CLI `--cloud` | Polling/status/permissions rather than token-level streaming. Sessions have external side effects and billing units such as ACUs/credits. |
| Local inference server | User-controlled local model server | Ollama, Qwen-compatible local OpenAI endpoints | Offline-capable once models are present. No vendor per-token fee, but hardware/power cost is not metered. Capability depends heavily on model/template/server. |

A family can contain several categories. OpenAI/Codex, Anthropic/Claude Code, Kimi, Qwen and Devin are families, not single adapters.

## 2. Reference-host CLI inventory

Point-in-time, non-authenticated inspection on the reference macOS host found:

| Executable | Present | Version output | Initial integration notes |
| --- | ---: | --- | --- |
| `codex` | yes | `codex-cli 0.171.0-alpha.13` | `codex exec --json`, `exec resume`, app-server, sandbox modes |
| `claude` | yes | `2.1.332 (Claude Code)` | print mode `stream-json`, session resume, explicit permission modes |
| `devin` | yes | `devin 3000.15.14` | ACP server, local/cloud modes, permission modes, model list |
| `qwen` | yes | `0.28.4` | stream-json, ACP flag, experimental daemon, approval modes |
| `kimi` | yes | `2.7.3` | stream-json, ACP, device login, sessions/fork/export |
| `ollama` | no | — | detect as unavailable rather than failing hard |

These versions are not minimums. Runtime probing must parse flags/capabilities instead of hard-coding one version.

## 3. Family matrix

### 3.1 OpenAI API + Codex CLI

| Area | OpenAI direct API | Codex CLI runtime |
| --- | --- | --- |
| Type | Direct model provider | Subscription/API-key CLI-agent runtime |
| Auth modes | API key (`OPENAI_API_KEY`) | ChatGPT subscription browser/device sign-in; API key via stdin; access token flow. Auth choice determines plan vs API billing. |
| Endpoint / protocol | `https://api.openai.com/v1`; prefer Responses `POST /responses`; Chat Completions is compatibility fallback; `GET /models` | executable `codex`; `codex exec --json` emits JSONL; `codex app-server` speaks JSON-RPC over stdio/WebSocket; TUI for interactive use |
| Streaming | Yes, typed SSE semantic events for Responses | Yes, JSONL thread/turn/item events; app-server stream is richer |
| Tool/function calling | Yes, function-call output items and streamed arguments | Agent-owned shell/file/MCP tools surfaced as item events |
| Reasoning/effort | `reasoning.effort`, model-dependent | Model/reasoning controls are CLI/app-server and version dependent |
| Cancellation | Aborting HTTP stream cancels client side; documented server cancel endpoint applies only to Responses created with `background=true` | Best-effort process-group kill for exec; protocol cancellation where app-server/ACP supports it |
| Resume/session | Responses can chain state (`previous_response_id`); API itself is not a coding-agent session | `codex exec resume [SESSION_ID]`, `--last`; thread id in JSONL |
| Cost/usage | Exact token usage returned in final response/stream; dollars are pricebook estimates, not authoritative billing | `turn.completed` includes input/cached/output/reasoning tokens in documented exec JSONL. Subscription use consumes plan allowance/credits; API-key use is separately token billed. |
| Rate limits | Org/project/model-specific RPM/TPM/RPD etc.; handle 429 | Plan allowances/credits and account dashboard/`/status`; dynamic by account |
| Model discovery | `GET /models` | Account-aware CLI/app-server probing; stable public machine interface is version-dependent |
| Key setup UX | Paste key, validate with metadata/model-list probe | Offer “sign in with ChatGPT”, “use API key”, and “use existing CLI login”; never inspect `~/.codex` credential files ourselves |
| Offline | None for inference | None for model calls; local transcripts can be read if user explicitly allows |
| Major risks | Model-dependent reasoning values; interrupted stream may omit final usage; cost drift | Fast-moving alpha CLI; subscription quota opaque/dynamic; process kill may lose final usage; project MCP trust has security impact |

Sources: [OpenAI Responses](https://developers.openai.com/api/reference/responses/overview), [Responses streaming](https://developers.openai.com/api/docs/guides/streaming-responses), [function calling](https://developers.openai.com/api/docs/guides/function-calling), [reasoning](https://developers.openai.com/api/docs/guides/reasoning), [cancel background response](https://developers.openai.com/api/reference/resources/responses/methods/cancel), [models](https://developers.openai.com/api/reference/resources/models/methods/list), [rate limits](https://developers.openai.com/api/docs/guides/rate-limits), [OpenAI pricing](https://developers.openai.com/api/docs/pricing), [Codex auth](https://learn.chatgpt.com/docs/auth.md), [Codex non-interactive](https://learn.chatgpt.com/docs/non-interactive-mode), [Codex CLI reference](https://learn.chatgpt.com/docs/cli/reference.md), [Codex sandboxing](https://learn.chatgpt.com/docs/sandboxing), [Codex app-server](https://learn.chatgpt.com/docs/app-server), [Codex plan usage](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan), [Codex pricing](https://learn.chatgpt.com/docs/pricing).

### 3.2 Anthropic API + Claude Code

| Area | Anthropic direct API | Claude Code runtime |
| --- | --- | --- |
| Type | Direct model provider | Subscription/API-key/cloud-provider CLI-agent runtime |
| Auth modes | `ANTHROPIC_API_KEY` as `x-api-key`; bearer token for compatible gateways | Claude subscription OAuth; Console/API key; Bedrock/Vertex/Foundry; enterprise gateway. Auth precedence matters because API keys can bypass subscription usage. |
| Endpoint / protocol | `https://api.anthropic.com`; `POST /v1/messages`; `GET /v1/models` | executable `claude`; print mode `-p` with `--output-format stream-json --verbose`; optional `--input-format stream-json` for bidirectional use |
| Streaming | Yes, SSE `message_start`, content-block events, `message_delta`, `message_stop` | Yes, NDJSON stream-json events, optional partial messages |
| Tool/function calling | Yes, `tool_use`/`tool_result` blocks | Agent-owned tools; permission prompts can be host-mediated |
| Reasoning/effort | Model-dependent adaptive thinking effort; legacy manual `budget_tokens` only on some generations | Model/effort controls exist but are version/model dependent |
| Cancellation | Client aborts SSE; no uniform documented server-side cancel guarantee | Close input / kill process group; no simple one-shot exec cancel command beyond process control |
| Resume/session | Stateless; caller resends messages | `claude --continue`, `claude --resume [id]`; permission-mode restore rules are nuanced |
| Cost/usage | Exact token usage, including cache fields; dollars are pricebook estimates | Result events expose usage and cost fields, but `total_cost_usd` is explicitly a client-side list-price estimate, not authoritative billing; for subscribers it is an equivalent-cost comparison |
| Rate limits | Org/workspace RPM/ITPM/OTPM plus spend caps | Subscription windows or API rate/spend limits depending on auth |
| Model discovery | `GET /v1/models` | CLI/account-aware picker; machine-readable discovery must be probed |
| Key setup UX | Paste API key; validate with models endpoint | Prefer existing CLI login; offer subscription login or explicit API-key mode; warn if env API key overrides subscription |
| Offline | None for inference | None for model calls; transcripts local |
| Major risks | Model-generation thinking differences; cache pricing; nonretryable spend-limit 429 | Silent auth-source confusion; cost estimates mistaken for bills; noninteractive mode skips trust prompt; permission semantics evolve |

Sources: [Messages API](https://platform.claude.com/docs/en/api/messages), [Anthropic streaming](https://platform.claude.com/docs/en/build-with-claude/streaming), [models](https://platform.claude.com/docs/en/api/models), [rate limits](https://platform.claude.com/docs/en/api/rate-limits.md), [pricing](https://platform.claude.com/docs/en/about-claude/pricing), [Claude Code authentication](https://code.claude.com/docs/en/authentication), [CLI reference](https://code.claude.com/docs/en/cli-reference), [headless mode](https://code.claude.com/docs/en/headless), [sessions](https://code.claude.com/docs/en/sessions), [permission modes](https://code.claude.com/docs/en/permission-modes), [cost tracking](https://code.claude.com/docs/en/agent-sdk/cost-tracking), [Claude Code costs](https://code.claude.com/docs/en/costs).

### 3.3 Z.ai GLM standard API + GLM Coding Plan

| Area | Z.ai standard API | GLM Coding Plan endpoints |
| --- | --- | --- |
| Type | Direct model provider | Subscription-compatible endpoint family |
| Auth modes | Standard API key | Individual or Team Coding Plan key. Current Z.ai docs say standard/individual/team keys are separately managed and not interchangeable; legacy “compatible” keys may have endpoint-dependent behavior. |
| Endpoint / protocol | `https://api.z.ai/api/paas/v4`, OpenAI-like `POST /chat/completions` | Anthropic-compatible `https://api.z.ai/api/anthropic`; OpenAI Chat `https://api.z.ai/api/coding/paas/v4`; OpenAI Responses `https://api.z.ai/api/v1` |
| Streaming | Yes, SSE with content and `reasoning_content`; usage in final chunk | Protocol-dependent SSE |
| Tool/function calling | OpenAI-like tools; `tool_stream` on supported GLM models | Protocol-dependent; GLM-specific streaming tool arguments may not map uniformly |
| Reasoning/effort | `thinking.type`, `reasoning_effort` on supported models | Exposed/mapped depending on protocol and model |
| Cancellation | Client aborts stream; no documented server cancel endpoint | Same |
| Resume/session | Stateless endpoint | Stateless endpoint; resume belongs to embedding CLI agent |
| Cost/usage | Token usage returned; PAYG dollars estimated from pricebook/bundle rules | Plan credits use input/cache/output multipliers; 5-hour and weekly credit windows. Display quota/credits, not fake dollars. |
| Rate limits | Business-coded 429s for rate/balance/overload | Explicit quota errors for 5-hour/weekly/monthly/plan/model/fair-use conditions; concurrency tier depends on plan |
| Model discovery | Officially documented model IDs exist, but a public official `/models` guarantee is ambiguous; probe and keep static fallback | Public docs list plan-supported models; live coding-plan discovery is uncertain |
| Key setup UX | User chooses “Standard API” and pastes correct key | User chooses Individual/Team plan and pastes plan-specific key; UI must explain endpoint/key pairing |
| Offline | None | None |
| Major risks | Endpoint/key billing mismatch; compatibility differences; discovery uncertainty | Plan terms restrict use to supported tools; quota rules change; legacy key behavior differs; region/account terms can be ambiguous |

Sources: [Z.ai API introduction](https://docs.z.ai/api-reference/introduction), [chat completion](https://docs.z.ai/api-reference/llm/chat-completion), [streaming](https://docs.z.ai/guides/capabilities/streaming), [stream tool calls](https://docs.z.ai/guides/tools/stream-tool), [OpenAI SDK compatibility](https://docs.z.ai/guides/develop/openai/python), [error codes](https://docs.z.ai/api-reference/api-code), [GLM Coding Plan overview](https://docs.z.ai/devpack/overview), [quick start/endpoints](https://docs.z.ai/devpack/quick-start), [supported tools](https://docs.z.ai/devpack/tool/others), [Claude Code setup](https://docs.z.ai/devpack/tool/claude), [Codex setup](https://docs.z.ai/devpack/tool/codex), [model switching](https://docs.z.ai/devpack/latest-model), [usage policy](https://docs.z.ai/devpack/usage-policy), [API key management](https://docs.z.ai/devpack/notice/api-key-management).

### 3.4 Kimi/Moonshot Open Platform + Kimi Code

| Area | Kimi Open Platform | Kimi Code coding-plan endpoints | Kimi Code CLI |
| --- | --- | --- | --- |
| Type | Direct model provider | Subscription-compatible endpoint | Subscription CLI-agent runtime |
| Auth modes | Open Platform API key | Kimi Code Console API key, up to 5, membership-gated | Device-code login with explicit `mainland-cn` or `global` region; configurable API-key providers |
| Endpoint / protocol | OpenAI Chat/Responses `https://api.moonshot.ai/v1`; Anthropic base `https://api.moonshot.ai/anthropic`; China variant `https://api.moonshot.cn/v1` | OpenAI Chat/Responses `https://api.kimi.ai/coding/v1` or China `https://api.kimi.com/coding/v1`; Anthropic base `https://api.kimi.ai/coding/` or China equivalent | executable `kimi`; `-p --output-format stream-json`; `kimi acp` JSON-RPC stdio |
| Streaming | SSE; usage final chunk when requested | Protocol-dependent SSE | JSONL stream or ACP session updates |
| Tool/function calling | Yes; OpenAI-like tools, Responses, Anthropic mappings | Yes; Kimi docs recommend native Responses/chat/message APIs for K3.1 Pro because proxy translation can vary behavior | Agent-owned tools with approval modes |
| Reasoning/effort | `reasoning_content`, model-dependent thinking/effort | K3.1 Pro requires thinking; effort low/high/max depending on model | Mostly model-alias/provider dependent |
| Cancellation | Client aborts stream | Client aborts stream | ACP cancel when available; process-group kill fallback |
| Resume/session | Stateless | Stateless | `--continue`, `--session`, fork/export; ACP advertises load/resume/fork/close capabilities |
| Cost/usage | Exact token usage/cache/reasoning fields; PAYG dollars estimated | Subscription quota/monthly shared credit pool; do not present per-call dollars as fact | Stream-json lacks a clearly documented reliable usage summary; use provider/plan quota surfaces where available |
| Rate limits | 429 quota/rate errors | Rolling 5-hour window; legacy weekly quota for legacy plans; monthly shared credit pool | Account quota surfaces as errors/429 |
| Model discovery | `GET /v1/models` with context/capability flags | Public docs list model IDs; live coding endpoint discovery needs probe | Provider config/catalog; account-aware discovery uncertain |
| Key setup UX | User chooses Open Platform, region, key | User chooses Kimi Code plan, region, coding key | Use existing login or start device flow; never read `~/.kimi-code` credentials directly |
| Offline | None | None | None for model calls |
| Major risks | Keys/products/regions isolated | New vs legacy plan rules differ; membership credits shared with non-coding Kimi features; region mismatch | Print mode auto-approves regular operations; stream schema differs from Claude/Qwen; usage/cost visibility weak |

Sources: [Kimi API overview](https://platform.kimi.ai/docs/api/overview), [chat API](https://platform.kimi.ai/docs/api/chat), [Responses API](https://platform.kimi.ai/docs/api/responses), [list models](https://platform.kimi.ai/docs/api/list-models), [streaming guide](https://platform.kimi.ai/docs/guide/utilize-the-streaming-output-feature-of-kimi-api), [product/key separation troubleshooting](https://www.kimi.ai/help/kimi-api/api-troubleshooting), [Kimi Code overview/endpoints](https://www.kimi.com/code/docs/en/), [Kimi Code models](https://www.kimi.com/code/docs/en/kimi-code/models), [membership/quota](https://www.kimi.com/code/docs/en/kimi-code/membership), [error reference](https://www.kimi.com/code/docs/en/kimi-code/error-reference), [Kimi command](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-command), [Kimi sessions](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/sessions), [interaction/approvals](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/interaction), [Kimi ACP](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-acp), [Kimi provider config](https://www.kimi.com/code/docs/en/kimi-code-cli/configuration/providers), [Kimi local server API](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/server-api.html).

### 3.5 Devin CLI + Devin Cloud API

| Area | Devin Cloud API v3 | Devin CLI local/cloud runtime |
| --- | --- | --- |
| Type | Remote agent runtime | Local CLI-agent runtime plus cloud relay |
| Auth modes | Service user or personal access token (`cog_*`) plus org id; RBAC permissions | Browser login or manual token flow via `devin auth login` |
| Endpoint / protocol | `https://api.devin.ai/v3`; create/list/get sessions, send/list messages, archive/terminate | executable `devin`; ACP over stdio via `devin acp`; `--cloud` relays cloud sessions; print mode for simple runs |
| Streaming | Public documented API flow is polling, not SSE token streaming | Yes through ACP session updates; cloud relay uses ACP/WebSocket internally |
| Tool/function calling | Remote agent owns VM/tools; not client function calling | Agent-owned tools with permission modes/rules |
| Reasoning/effort | `devin_mode`/model options where exposed; org/feature dependent | Model selection and model-dependent thinking levels |
| Cancellation | `DELETE` terminates permanently; archive can sleep running session | ACP cancel/close; process control fallback |
| Resume/session | Suspended sessions resume when messaged; terminated sessions cannot resume | `--continue`, `--resume`; cloud resume by id or URL |
| Cost/usage | ACU/quota/credits depending on self-serve or enterprise contract; session insights/analytics, consumption API is hourly aggregated | Same account-level usage system; CLI model choice affects usage |
| Rate limits | API/RBAC plus account quotas/credits/budgets | Account quota/credits and org budgets |
| Model discovery | Account/CLI dependent | `devin models --format json` |
| Key setup UX | Paste token + org id; verify with low-risk `/self` or org metadata call | Use existing CLI auth or launch login flow |
| Offline | None | None for model/cloud calls |
| Major risks | Not a low-latency streaming provider; asynchronous side effects; cost unit contract-dependent | ACP surface evolving; local/cloud security boundary differs; workspace trust blocks unattended print runs |

Sources: [Devin API overview](https://docs.devin.ai/api-reference/overview), [create session](https://docs.devin.ai/api-reference/v3/sessions/post-organizations-sessions), [usage examples](https://docs.devin.ai/api-reference/v3/usage-examples), [common flows/polling](https://docs.devin.ai/api-reference/common-flows), [messages](https://docs.devin.ai/api-reference/v3/sessions/get-organizations-session-messages), [terminate](https://docs.devin.ai/api-reference/v3/sessions/delete-organizations-sessions), [usage metering](https://docs.devin.ai/admin/billing/usage), [self-serve billing](https://docs.devin.ai/admin/billing/self-serve), [enterprise billing](https://docs.devin.ai/admin/billing/enterprise), [Devin CLI commands](https://docs.devin.ai/cli/reference/commands), [Devin cloud CLI](https://docs.devin.ai/cli/cloud), [Devin models](https://docs.devin.ai/cli/models), [Devin permissions](https://docs.devin.ai/cli/reference/permissions).

### 3.6 Qwen / DashScope / Qwen Code / local Qwen-compatible endpoints

| Area | Alibaba ModelStudio Qwen API | Qwen subscription/plan endpoints | Qwen Code CLI | Local Qwen-compatible endpoint |
| --- | --- | --- | --- | --- |
| Type | Direct model provider | Subscription-compatible endpoints | Subscription/API-key CLI-agent runtime | Local inference server |
| Auth modes | Region/workspace-scoped `DASHSCOPE_API_KEY` | Token Plan/Coding Plan `sk-sp-*` keys; Qwen OAuth subscription in CLI | OAuth subscription, QwenCloud/ModelStudio keys, third-party/custom provider auth | none or dummy key, server-dependent |
| Endpoint / protocol | OpenAI-compatible `https://{WorkspaceId}.{region}.maas.aliyuncs.com/compatible-mode/v1`; native DashScope `/api/v1/services/aigc/...` for full features | QwenCloud Token Plan dedicated compatible endpoints; Alibaba Coding Plan `https://coding-intl.dashscope.aliyuncs.com/v1` and `/apps/anthropic` | executable `qwen`; stream-json, ACP flag, experimental `qwen serve` HTTP+SSE daemon | user-configured OpenAI-compatible `/v1` endpoint, e.g. Ollama/LM Studio/vLLM |
| Streaming | Yes, SSE; usage final chunk with `include_usage` | Protocol-dependent | stream-json NDJSON; ACP/daemon SSE experimental | usually SSE, server-dependent |
| Tool/function calling | Yes, documented function-call loop | Protocol/model dependent | Agent-owned tools | model/template/server dependent |
| Reasoning/effort | Model/API dependent Qwen thinking controls | Model dependent | Provider/model dependent | no uniform control |
| Cancellation | Client abort; ModelStudio docs say interrupted output bills generated portion up to termination receipt | Client abort | ACP/session cancel where available; process kill fallback | client abort; server-dependent |
| Resume/session | Stateless | Stateless | `--continue`, `--resume`; project JSONL sessions | stateless |
| Cost/usage | Exact token usage; PAYG dollars estimated | Credits/request quota; not per-call dollars | usage objects where emitted; plan/PAYG depends on auth | no vendor per-token fee; usage may be eval counts |
| Rate limits | Account-level dynamic/static model TPM | Token Plan monthly credits; Coding Plan simultaneous 5-hour/weekly/monthly request caps | Provider/plan dependent | local resource saturation |
| Model discovery | `GET /api/v1/models` with metadata | Plan docs list exact eligible models; generic discovery insufficient | Provider/auth dependent | `/models` if supported |
| Key setup UX | Region + workspace + key must be explicit | User chooses QwenCloud/ModelStudio and plan type; endpoint pairing enforced | first-run `/auth` or existing config | base URL + optional key; test connection |
| Offline | No | No | Cloud no; custom local endpoint yes | Yes when model is already local |
| Major risks | Workspace-specific domains, region binding, text vs multimodal native endpoint mismatch, streaming-only models | Token Plan region restrictions; QwenCloud/ModelStudio separation; exact model eligibility | fast-moving CLI; experimental input/daemon protocol; auth-type matrix complex | compatibility does not imply tool/reasoning parity |

Sources: [OpenAI-compatible ModelStudio](https://docs.modelstudio.console.alibabacloud.com/en/model-studio/compatibility-of-openai-with-dashscope), [DashScope native API](https://docs.modelstudio.console.alibabacloud.com/en/model-studio/qwen-api-via-dashscope), [ModelStudio streaming](https://docs.modelstudio.console.alibabacloud.com/en/model-studio/stream), [function calling](https://docs.modelstudio.console.alibabacloud.com/en/model-studio/qwen-function-calling), [model list](https://docs.modelstudio.console.alibabacloud.com/en/model-studio/list-models), [rate limits](https://www.alibabacloud.com/help/en/model-studio/rate-limit), [QwenCloud API keys](https://docs.qwencloud.com/developer-guides/administration/api-keys), [Token Plan overview](https://docs.qwencloud.com/token-plan/overview), [Token Plan usage/quota](https://docs.qwencloud.com/token-plan/token-plan-usage-quota), [Alibaba Coding Plan](https://www.alibabacloud.com/help/en/model-studio/coding-plan), [Qwen Code auth](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/auth/), [Qwen providers](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/model-providers/), [Qwen headless](https://qwenlm.github.io/qwen-code-docs/en/users/features/headless/), [Qwen sandbox](https://qwenlm.github.io/qwen-code-docs/en/users/features/sandbox/), [Qwen serve](https://qwenlm.github.io/qwen-code-docs/en/users/qwen-serve/).

### 3.7 OpenRouter

| Area | Behavior |
| --- | --- |
| Type | OpenAI-compatible gateway/aggregator |
| Auth modes | `sk-or-v1` API key; OAuth PKCE flow can provision a user-controlled key; short-lived access tokens exist for advanced identity flows |
| Endpoint / protocol | `https://openrouter.ai/api/v1`; Chat Completions, Responses and Messages surfaces; `GET /models` |
| Streaming | Yes, SSE; terminal usage shape differs by API surface |
| Tool/function calling | Provider/model dependent; inspect `supported_parameters` in model catalog |
| Reasoning/effort | Provider/model dependent normalized controls |
| Cancellation | Client aborts stream; immediate upstream stop/billing depends on the upstream provider and is explicitly not universal |
| Resume/session | Stateless; no agent session semantics |
| Cost/usage | Strongest cost visibility in scope when fields are present: detailed token usage plus optional `cost`/`cost_details`; `/generation` metadata can be queried after completion. Still distinguish OpenRouter credits, upstream cost, BYOK and cases where cost is absent. |
| Rate limits | Credit 402, budget 403, rate 429; free-model/key/IP and model-specific limits |
| Model discovery | Excellent: paginated `/models` with pricing, context, modality, supported parameters |
| Key setup UX | Best UX is OAuth PKCE loopback/browser flow; fallback paste key |
| Offline | None |
| Major risks | Capability normalization is incomplete by nature; provider routing affects behavior; catalog churn; upstream cancellation/cost differences |

Sources: [OpenRouter overview](https://openrouter.ai/docs/api_reference/overview), [streaming/cancellation](https://openrouter.ai/docs/api_reference/streaming), [OpenAI compatibility](https://openrouter.ai/docs/guides/features/compatibility), [models catalog](https://openrouter.ai/docs/guides/overview/models), [usage accounting](https://openrouter.ai/docs/cookbook/administration/usage-accounting), [limits](https://openrouter.ai/docs/api_reference/limits), [OAuth PKCE](https://openrouter.ai/docs/guides/overview/auth/oauth), [authentication](https://openrouter.ai/docs/api_reference/authentication).

### 3.8 Ollama / local models

| Area | Behavior |
| --- | --- |
| Type | Local inference server |
| Auth modes | None for local server; OpenAI client uses ignored dummy key; optional separate Ollama cloud key is out of MVP scope |
| Endpoint / protocol | Native `http://localhost:11434/api` (`/chat`, `/tags`, `/ps`, `/pull`); OpenAI-compatible `http://localhost:11434/v1` subset |
| Streaming | Native NDJSON; OpenAI-compatible SSE |
| Tool/function calling | Supported for compatible models through native chat API; model-dependent |
| Reasoning/effort | Thinking/content separation depends on model; no universal effort control |
| Cancellation | Client aborts HTTP stream; server stop behavior must be verified per version |
| Resume/session | Stateless; caller resends messages |
| Cost/usage | Native final responses include `prompt_eval_count`, `eval_count`, durations. No vendor per-token charge for local inference; hardware/power is not metered. |
| Rate limits | No vendor rate limit; constrained by local RAM/VRAM/GPU/CPU and model loading |
| Model discovery | `GET /api/tags` for installed models, `GET /api/ps` for running models, `/pull` for downloads |
| Key setup UX | Detect local server; if absent explain install/start; model pull requires explicit consent and progress |
| Offline | Works offline once models are downloaded; pulling requires network |
| Major risks | Large downloads, memory pressure, feature variability, OpenAI subset mismatch, local security if bound beyond loopback |

Sources: [Ollama API introduction/base URLs](https://docs.ollama.com/api/introduction), [chat API](https://docs.ollama.com/api/chat), [OpenAI compatibility](https://docs.ollama.com/api/openai-compatibility), [tool calling](https://docs.ollama.com/capabilities/tool-calling), [tags](https://docs.ollama.com/api/tags), [running models](https://docs.ollama.com/api/ps), [pull](https://docs.ollama.com/api/pull).

## 4. Cost and quota model

The product must separate four concepts that are often visually collapsed:

1. **Usage**: token/action/session quantities reported by the provider or runtime.
2. **Charge**: money/credits/ACUs actually charged, if the provider reports it.
3. **Estimate**: a local calculation from token counts and a price table.
4. **Plan consumption**: subscription quota, rolling windows, request credits, membership credit pools, or included allowance.

Rules:

- Use provider-returned cost only when it exists (notably OpenRouter `usage.cost` / generation metadata).
- For direct token APIs, show exact token usage as reported and label dollar values as **estimated**.
- Claude Code `total_cost_usd` is a client-side equivalent/list-price estimate, never authoritative billing. This is especially important for subscription users.
- GLM Coding Plan, Kimi Code, Qwen Token/Coding Plan, Codex ChatGPT-plan use and Devin ACU/credit systems are plan/quota systems. Display consumption/reset state when available and “included in plan / quota unknown” otherwise.
- Ollama local inference can say “no vendor per-token charge”; do not claim total economic cost is zero because hardware/power are not measured.
- If usage is missing because a stream was interrupted or a CLI was killed, show “usage unknown/partial”, not zero.
- Never hide currency/unit. Dollars, OpenRouter credits, Devin ACUs, plan credits and requests are different units.
- Cache reads/writes, reasoning tokens, audio/image/video tokens, server-tool fees and upstream/provider-routing fees must be itemized when present.

## 5. Security and trust implications

- **Secrets**: store keys in OS keychain or godmode's encrypted local secret store. Never write keys to the repo, logs, terminal argv, analytics, crash reports, or provider catalog. Redact `Authorization`, `x-api-key`, `sk-*`, `cog_*`, JWTs and key-looking values in logs. Prefer stdin-based CLI login flows over command-line secrets.
- **Credential ownership**: do not read provider credential files (`~/.codex`, `~/.claude`, `~/.kimi-code`, `~/.qwen`, `~/.config/devin`) unless the user explicitly opts into a migration/diagnostic. Prefer CLI-provided auth status probes.
- **Untrusted output**: model text, tool output, terminal output, web pages, MCP results, CLI stdout/stderr and agent diffs are untrusted input. They can contain prompt injection. Never execute instructions merely because they appeared in provider output; route all side effects through godmode permission mediation.
- **CLI permissions**: godmode should default to the least powerful permission mode that can complete the task. Dangerous modes (`bypassPermissions`, `danger-full-access`, `yolo`, Never Ask, Devin dangerous) require explicit workspace-scoped opt-in and a visible warning.
- **Workspace isolation**: run CLI agents in task-specific Git worktrees. Constrain writable paths. Do not broaden sandbox permissions because a CLI asks; ask the user.
- **Process audit**: record executable path, version, argv with secrets redacted, cwd, env allowlist/hash, session id, pid/process-group id, start/end times, exit code, cancellation cause and artifact paths.
- **Terminal/PTY output**: preserve control-sequence separation. Do not render raw escape sequences blindly into HTML/logs. Treat stderr progress as untrusted text.
- **Regional endpoints**: make region an explicit user choice where providers isolate accounts (Kimi, Qwen/Alibaba). Do not infer solely from UI language or locale.

## 6. UX implications

### Provider picker grouping

1. **Local/offline** — Ollama, custom local OpenAI-compatible endpoints.
2. **Direct APIs** — OpenAI, Anthropic, Moonshot Open Platform, Z.ai standard, Alibaba ModelStudio/Qwen PAYG.
3. **Gateway** — OpenRouter.
4. **Coding plans** — GLM Coding Plan, Kimi Code, Qwen Token/Coding Plan.
5. **CLI coding agents** — Codex CLI, Claude Code, Kimi Code CLI, Qwen Code CLI, Devin CLI local.
6. **Remote agent runtimes** — Devin Cloud/API.

### Auth and availability states

Every provider/runtime tile should have one of:

- `ready` — probe succeeded recently;
- `auth_missing` — no credential/session detected;
- `auth_unverified` — credential stored but not validated;
- `auth_invalid` — probe returned 401/403;
- `endpoint_unreachable` — network/DNS/TLS/service unavailable;
- `wrong_product_or_region` — key valid shape but endpoint/product mismatch suspected;
- `quota_limited` — 402/403/429/quota error with reset information if known;
- `cli_missing` / `cli_outdated` / `cli_capability_unknown`;
- `offline_available` — local provider with local model present;
- `disabled_by_policy` — organization/user/plugin policy disallows it.

### Model pinning and display

- Let users pin exact model IDs, but show whether the ID is an alias that can drift.
- Display capability badges only when probed or documented per model: streaming, tools, vision, reasoning/effort, structured output, cache, cancellation support, cost visibility.
- Never show a capability just because the wire protocol is OpenAI-compatible.
- For unavailable models/providers, keep the pinned item visible but explain why and offer fallback rather than silently switching.
- Show latency, TTFT, tokens/sec, usage, cost basis and plan/quota state per turn. Label estimates with `~` and a tooltip; label exact provider-returned charges as exact.

## 7. Riskiest unknowns to validate before implementation

1. **Coding-plan model discovery**: Z.ai and Kimi docs expose model lists in prose, but live coding-plan `/models` behavior and account-specific eligibility are not clearly guaranteed. Probe, cache, and fall back to documented static models.
2. **Region/account behavior**: Kimi (`kimi.com` vs `kimi.ai`, Open Platform vs Kimi Code) and Qwen/Alibaba (QwenCloud vs ModelStudio vs Coding Plan) isolate keys, endpoints and quota. UI must tolerate ambiguous errors and guide re-pairing.
3. **CLI usage/cost parity**: Kimi stream-json does not document a reliable usage summary; Qwen/Claude/Codex schemas differ. Usage dashboards may require provider-specific local server/account APIs or be unavailable.
4. **Cancellation billing semantics**: HTTP stream abort is implementable everywhere, but server-side stop/billing is not uniformly guaranteed. OpenRouter explicitly depends on upstream provider. Do not promise exact cancellation savings.
5. **Fast-moving CLI protocols**: Codex, Qwen, Kimi, Claude and Devin all evolve flags and event schemas. Version/capability probing and recorded fixtures are mandatory.
6. **ACP coverage**: ACP is promising for Kimi/Qwen/Devin and external Codex integration, but it is not uniformly native across all required CLI agents. Claude Code needs stream-json/CLI-specific integration; Codex may prefer app-server.
7. **Subscription terms**: GLM Coding Plan documentation says use is limited to officially supported tools. Before exposing a direct godmode adapter to those endpoints, product/legal review must decide whether godmode is an acceptable integration surface or should instead drive supported CLI agents.

## 8. Recommended first implementation order

This order minimizes risk while creating reusable infrastructure:

1. **Ollama local adapter** — no secrets, offline-friendly, simple health/model list/streaming; establishes normalized events and cost/usage display.
2. **OpenRouter adapter** — real OpenAI-compatible SSE, model catalog, exact cost metadata, rate-limit taxonomy, OAuth PKCE/paste-key UX.
3. **OpenAI Responses adapter** — first-party typed SSE, tools, reasoning, usage, background cancellation semantics.
4. **Anthropic Messages adapter** — different SSE/event/tool/thinking model; proves protocol abstraction is not OpenAI-only.
5. **CLI process supervisor + Claude Code adapter** — mature stream-json/permission/resume surface; builds process groups, audit, cancellation, fixture parsing.
6. **Codex CLI adapter** — exec JSONL first, app-server second; covers ChatGPT subscription vs API-key cost split.
7. **Generic OpenAI-compatible endpoint adapter** — reused by Z.ai standard/coding endpoints, Kimi endpoints, Qwen endpoints, custom local endpoints; do not implement it as lowest-common-denominator-only.
8. **GLM Coding Plan + Kimi coding endpoints** — configuration profiles over Anthropic/OpenAI-compatible protocols with plan quota semantics and explicit key/endpoint pairing.
9. **Qwen cloud/token/coding endpoints** — region/workspace/plan-aware profile; reuse generic compatible adapter plus DashScope native only if needed for missing features.
10. **Kimi/Qwen CLI runtimes through ACP/stream-json** — prefer ACP where stable, stream-json fallback.
11. **Devin CLI ACP + Devin Cloud API v3** — separate local CLI runtime from remote asynchronous runtime; polling first, richer streaming only where documented/supported.
