# godmode product and architecture decisions

This log records decisions that affect product direction. Product/UX/extensibility decisions are written as dated entries; architecture decisions use concise ADR records. Implementation detail belongs in the architecture documents and code.

## 2026-11-26 — UX direction: orchestration-first field console

Decision: godmode's first UX direction is an orchestration-first, dark-first developer control plane using the original “Field Console” visual language defined in `docs/UX-BLUEPRINT.md` and `design/tokens.json`.

Reason: the product thesis requires fast supervision, reviewability, cancellation, cost transparency, and parallel task control. A chat-centered or generic AI-assistant interface would hide exactly the operational state that makes the product trustworthy.

Implementation consequence: implementation workers should treat tasks, workers, evidence, provider state, budgets, review gates, and keyboard operation as first-class UI requirements rather than later additions.

## 2026-11-26 — Extensibility enforcement belongs in the Rust core

Decision: the Rust core owns permission enforcement, process supervision, secret resolution, audit persistence and tool mediation; the React frontend only renders state and approval UX.

Reason: a local-first agent control plane needs a single trusted enforcement point that cannot be bypassed by UI extensions or untrusted content.

## 2026-11-26 — godmode uses its own manifest and packaging model

Decision: plugins use `plugin.json` with `manifestVersion`, reverse-DNS IDs, semver versions, explicit capabilities and `.gmpkg` packaging; godmode does not copy another product's plugin format wholesale.

Reason: the product needs an independent identity and a capability model designed around agentic work, reverse engineering and reviewable orchestration.

## 2026-11-26 — extension code uses least-powerful runtime lanes

Decision: declarative contributions are preferred; custom UI runs isolated from the main React application; portable logic should move toward WASM; native helper processes require stronger trust.

Reason: this gives useful extensibility without pretending that unsigned in-process code is safe.

## 2026-11-26 — target output is evidence, not instructions

Decision: reverse-engineering output, browser/page content, terminal output, MCP results and other target-derived text carry untrusted-content provenance and must not be obeyed as instructions.

Reason: prompt injection is an expected property of the workflows godmode is designed to inspect.

## 2026-11-26 — MCP starts with explicit local stdio servers

Decision: initial MCP work is contract/configuration first. In P0 an approved workspace/user MCP configuration may be parsed, fingerprinted and displayed, but MCP execution is disabled; one user-pinned local stdio smoke-test server is a post-P0 controlled hardening proof. General multi-server use is P1, and remote servers/marketplace discovery are P2. All MCP tools use per-tool namespacing, secrets by reference and audited calls.

Reason: this preserves local-first control while still enabling the most useful existing MCP integrations.

## 2026-11-26 — P0 is one trustworthy provider/task loop, not integration breadth

Decision: P0 is limited to one schema-driven local vertical slice: project/task persistence, normalized provider streaming/cancellation/usage, budget enforcement, one dedicated worktree, nine narrow brokered tools, audit/evidence/recovery, the one-primary-surface shell, the hello-panel contract proof and reviewed skill loading. Browser control, artifact/reverse-engineering depth, broad MCP, plugin breadth, split main surfaces, model comparison and multi-agent fan-out are P1/P2.

Reason: implementation sequencing was too broad and risked building extension surface area before the core task lifecycle was trustworthy. Provider/runtime adapter infrastructure and a reliable lifecycle must come first.

Implementation consequence: `docs/P0-SPEC-ADDENDUM.md` is normative when older draft prose conflicts. Implementation workers must label deferred tradeoffs P1/P2 rather than preserving contradictions.

## 2026-11-26 — Canonical contracts and capability normalization

Decision: machine-readable JSON Schema draft 2020-12 contracts under `schemas/` are canonical for plugin manifests, skill frontmatter, tool specs/envelopes, capability requests/grants, approval decisions, task/worker snapshots, provider stream events, usage/cost records, evidence references and audit events. Capabilities are always structured objects with normalized dot IDs, structured scopes and explicit `approvalMode`; `approval: never` and mixed string/nested-object forms are invalid.

Reason: referenced contracts did not exist and capability semantics were ambiguous, making independent implementation impossible without guessing.

## 2026-11-26 — P0 shell uses one primary surface with tabs

Decision: the P0 shell has one visible primary surface with tabs (`Thread`, `Editor`, `Diff`, `Orchestration`, `Usage`, `Settings`). Files is a navigator tree that opens the Editor tab, not a separate main surface. Terminal/checks/logs live in the bottom console. Plugin panels may target inspector/bottom-console in P0; plugin main tabs and split main layouts are P1.

Reason: the previous documents simultaneously implied one primary surface and a thread/editor split, and Files was inconsistently classified.

## 2026-11-26 — Workspace skills and executable integrations are inert until fingerprinted/reviewed

Decision: workspace skills, MCP servers and CLI runtimes start inert/unreviewed. Approval records provenance, executable/version/hash metadata where practical, capability scope and fingerprint. Content or capability drift invalidates trust. Workspace skills cannot silently shadow trusted IDs.

Reason: repository-controlled instructions and executables are supply-chain and prompt-injection inputs, not ambient trusted configuration.

## 2026-11-26 — Hard budgets cancel real work; secrets have honest residual risk

Decision: hard budget enforcement is preflight rejection plus real mid-stream cancellation, never “pause streaming” while work continues. Continuation after a cap is a new linked turn. Provider cost states are `reported`, `estimated`, `unknown`, `subscription` and `quota`. Projects store only non-secret account references; user-level secret storage owns key material. Godmode honestly discloses that it cannot fully control secrets after injection into CLI/native process memory or environment.

Reason: pausing cannot enforce spend, cost data is not uniformly available, and pretending native secret injection is fully contained would be misleading.

# Architecture decision records

## ADR-001: Local-first is a hard product boundary

- **Status:** accepted
- **Decision:** Projects, orchestration state, provider usage, evidence, memory and audit data must work locally without a cloud account or required network service.
- **Why:** The product thesis is user control, transparency and portability. A required cloud control plane would weaken trust and make offline/sensitive-repository use impossible.
- **Consequences:** Cloud/team features are additive replication/sync layers. Local schema design must preserve IDs, events and artifact references needed for later sync.

## ADR-002: Use SQLite as the system of record with a hybrid relational/event-journal model

- **Status:** accepted
- **Decision:** Store current state in relational SQLite tables and write an append-only `domain_events` journal in the same transactions. Do not use pure event sourcing for every read model.
- **Why:** Relational state gives fast local queries and simple invariants, while the journal gives crash recovery, auditability, causality and a future sync foundation. Pure event sourcing would add complexity before the product needs it.
- **Consequences:** SQLite runs in WAL mode with one owned write connection. Mutations must be transactional, bounded and never held open across provider/network/process waits.

## ADR-003: Keep the domain core independent of adapters

- **Status:** accepted
- **Decision:** `godmode-core` defines domain entities, state machines and ports. SQLite, providers, runtime processes, Git, indexing, memory, cost and plugins are adapters that depend inward on core contracts.
- **Why:** This prevents provider protocols, SQL details and process control from contaminating orchestration policy. It also makes adapters replaceable and testable.
- **Consequences:** `godmode-app` is the composition root that wires concrete crates. Adapter crates must not depend on `godmode-orchestrator`; orchestration uses core ports only.

## ADR-004: A deterministic Rust coordinator owns orchestration truth

- **Status:** accepted
- **Decision:** Scheduling, worker leases, DAG validation, cancellation cascades, capability checks and crash recovery are deterministic Rust responsibilities. LLM agents can propose plans and review outcomes but cannot directly mutate authoritative scheduler state.
- **Why:** Agentic systems fail dangerously when probabilistic models control concurrency, retries and destructive effects without deterministic guardrails.
- **Consequences:** Planner/implementer/reviewer roles exchange structured contracts and evidence. The coordinator can reject invalid plans, duplicate workers, expired leases and unsafe retries.

## ADR-005: Make the task the unit of isolation, review and cost attribution

- **Status:** accepted
- **Decision:** A task owns one line of work. It is the unit to which workers, turns, worktrees, checkpoints, artifacts, usage events, review gates and escalations attach.
- **Why:** Users need to understand and control parallel agentic work. A chat-only model cannot reliably answer “what changed, what did it cost, what is still running, and can I stop it?”
- **Consequences:** Threads remain useful conversation surfaces, but they are not execution ownership boundaries. Parallel task safety is designed around task ownership and dependencies.

## ADR-006: Use one dedicated mutable Git worktree per mutable task

- **Status:** accepted
- **Decision:** Mutable implementation tasks receive a dedicated worktree and branch. Read-only research may use snapshots, but parallel mutable tasks must not share a working tree.
- **Why:** This is the simplest reliable way to keep concurrent agents from overwriting each other while preserving independent diffs and checkpoints.
- **Consequences:** Worktree ownership is transactional and unique. Cleanup is separate from cancellation because dirty trees can be evidence. Integration/conflict risk still needs review when tasks touch overlapping files.

## ADR-007: Provider traffic streams directly to providers with no mandatory proxy

- **Status:** accepted
- **Decision:** `godmode-providers` connects directly to configured endpoints such as OpenRouter or Ollama using persistent connection pools and streaming protocols. No product-controlled proxy is required.
- **Why:** Direct access minimizes latency, reduces cost opacity, avoids a central custody point for user traffic and aligns with local-first control.
- **Consequences:** The provider adapter must implement cancellation, retries, connection reuse, rate-limit handling and usage normalization locally. Enterprise/team policy gateways can be optional adapters later.

## ADR-008: Cancellation must terminate real work, not just hide output

- **Status:** accepted
- **Decision:** Cancellation propagates through durable state, provider request cancellation, runtime process-group shutdown and child-task cascades. Partial output and usage are preserved as cancelled evidence.
- **Why:** A user who presses stop expects spend, process execution and side effects to stop. Ignoring tokens in the UI while work continues would violate trust.
- **Consequences:** Every turn/worker/task needs scoped cancellation tokens and idempotent terminal-state transitions. Runtime adapters must manage process groups rather than single child processes.

## ADR-009: Treat retry safety as an effectfulness problem

- **Status:** accepted
- **Decision:** Retry pure generation according to error class, but never blindly retry effectful file/process/Git/browser operations after dispatch. Effectful operations use an operation journal and deterministic operation IDs for crash reconciliation.
- **Why:** Retrying an unknown side effect can corrupt repositories, duplicate external actions or hide the real state of the system.
- **Consequences:** Recovery distinguishes safe retries from unknown side effects. Unknowns are escalated or inspected rather than silently repeated.

## ADR-010: Review requires independent evidence, not implementer self-reporting

- **Status:** accepted
- **Decision:** Implementation completion produces an immutable result manifest linking diffs, commands, checks, logs, browser evidence, cost, risks and missing evidence. Reviewer and security roles use fresh contexts.
- **Why:** Agents are prone to overclaiming and carrying forward rationalizations. Independent review against artifacts improves trustworthiness and makes failures inspectable.
- **Consequences:** Missing evidence is explicit and never equivalent to passing. High-risk changes can require human approval. Waivers need actor, reason and audit records.

## ADR-011: Use a capability-based security model

- **Status:** accepted
- **Decision:** Filesystem, process, network, provider, Git, browser, memory and plugin access are represented as scoped capability grants. High-risk capabilities require explicit approval and are audit-logged.
- **Why:** Agentic tools otherwise accumulate ambient authority, especially when plugins/MCP tools and shell commands are involved. Capabilities make authority visible and revocable.
- **Consequences:** Plugins and MCP integrations must declare capabilities. Denials need actionable UX. The model cannot grant itself new authority.

## ADR-012: Secrets live in platform secret storage; the database stores references only

- **Status:** accepted
- **Decision:** Provider credentials are stored in the operating-system keychain where available. SQLite stores `secret_ref` metadata, never key material. Logs/artifacts use redaction as defense-in-depth.
- **Why:** A local-first product will be used on sensitive repositories and must minimize credential exposure. Database backups, sync artifacts and logs must not become secret leaks.
- **Consequences:** Secret access is audited without recording values. Sync excludes provider secrets by default. Keychain fallback behavior needs careful platform-specific design before implementation.

## ADR-013: Use Tauri 2 + Rust core + React/TypeScript, with transport-neutral contracts

- **Status:** accepted
- **Decision:** The desktop shell is Tauri 2. Complex interactive surfaces use React/TypeScript. Frontend payloads come from generated/versioned contracts shared by Tauri commands and the optional Axum loopback API.
- **Why:** This matches the desired desktop footprint, native integration and UI iteration speed while keeping the Rust core authoritative. Transport-neutral contracts avoid duplicating behavior for headless or future remote control.
- **Consequences:** The frontend does not own authoritative orchestration state. Contract generation and schema versioning are required early to prevent drift.

## ADR-014: Extensibility is structured around tools, plugins, skills and capability-scoped integrations

- **Status:** accepted
- **Decision:** Tools expose typed operations, plugins package UI/commands/themes/integrations, skills are versioned repeatable agent procedures, and MCP/reverse-engineering integrations enter through the same capability boundary.
- **Why:** The product needs long-term extensibility without turning every extension into unrestricted host code or confusing instructions with executable authority.
- **Consequences:** A manifest format and compatibility/versioning rules are architectural prerequisites. Native/script plugins should be process-isolated if introduced.

## ADR-015: Team/cloud sync is deferred but must be architecturally additive

- **Status:** accepted
- **Decision:** Do not build cloud sync in the MVP. Design IDs, events, artifacts and actor metadata so an optional encrypted `godmode-sync` replication layer can be added later.
- **Why:** Team sync is explicitly later in the product brief, but retrofitting replication onto purely local mutable state would be costly. Additive design preserves the local-first promise.
- **Consequences:** Conflicts, encryption, sharing and artifact replication require a separate design spike. Provider secrets are not synced by default.

## ADR-016: Use UUIDv7-style identifiers plus database sequences for ordering

- **Status:** accepted
- **Decision:** Public entity IDs use UUIDv7 text values. SQLite uses integer sequences for strict local journal/audit ordering.
- **Why:** UUIDv7 values are collision-resistant, roughly time-ordered and suitable for future multi-machine sync. Integer sequences provide unambiguous local ordering and efficient indexing.
- **Consequences:** Application code must not infer exact ordering across machines from IDs alone. Journal sequence remains local-machine ordering; sync needs causality/version metadata.

## ADR-017: Cost is recorded as integer micro-USD with explicit estimation status

- **Status:** accepted
- **Decision:** `usage_events.cost_micro_usd` is a nullable integer micro-USD value, and `cost_status` distinguishes `reported`, `estimated`, `unknown`, `subscription` and `quota`.
- **Why:** Floating-point money values are error-prone, while provider usage is not always known precisely. Subscription/CLI plans and quota systems may expose consumption without a per-turn dollar price. Explicit status avoids pretending estimates or plan usage are exact spend.
- **Consequences:** Pricing catalog versions must be retained with usage records when estimating. Non-USD display conversion is a UI/reporting concern, not the canonical internal unit. `subscription` and `quota` records still carry token/latency/quota metadata when known.

## ADR-018: Exact Git implementation library is deferred behind `godmode-git`

- **Status:** deferred
- **Decision:** The architecture fixes the Git port and worktree/checkpoint semantics, but not the exact implementation crate or binary mix.
- **Why:** Worktree lifecycle, partial failure cleanup and porcelain compatibility are implementation-sensitive. A small spike should compare mature library/binding behavior before locking the dependency.
- **Consequences:** This is an unresolved implementation tradeoff, not an unresolved architecture boundary. No crate outside `godmode-git` may depend on the chosen Git library API.

## ADR-019: MVP prioritizes one trustworthy task lifecycle before broad agent swarms

- **Status:** accepted
- **Decision:** Implement single-task execution, worktree binding, streaming cancellation, evidence, usage and recovery first. DAG fan-out, planner delegation and rich escalation types follow after the base lifecycle is reliable.
- **Why:** Parallel agent orchestration amplifies any weakness in cancellation, persistence or isolation. Trust must be earned in the smallest execution loop first.
- **Consequences:** Schema and APIs still model DAGs, roles and multi-worker concepts from day one so the MVP does not paint the product into a chat-only corner.

## ADR-020: Use `rusqlite` behind a dedicated store boundary initially

- **Status:** accepted
- **Decision:** Implement `godmode-store` with `rusqlite`, isolating blocking database work behind the store port and dedicated writer/reader execution strategy rather than exposing database types to the async domain core.
- **Why:** The hybrid relational/event-journal design needs precise local transaction control more than it needs a database-independent async ORM. A small synchronous binding fits SQLite's single-writer reality and makes transactional invariants easier to reason about.
- **Consequences:** This choice is hidden inside `godmode-store`; migration tooling remains an implementation detail of that crate. If profiling or operational experience favors another SQLite layer, the port boundary should contain the change.

## ADR-021: Provider streams use strict closed payload variants and exact terminal truth

- **Status:** accepted
- **Decision:** Provider-stream v1 uses a discriminated closed payload variant for each event type, with `additionalProperties: false` on normalized payload objects and shared usage/cost/error definitions. `lifecycle`, `permission_request`, `quota_update`, `rate_limit_update` and `provider_status` are explicitly nonterminal; only `completed`, `error` or `cancelled` records terminal truth. Cancellation reasons are hyphenated durable identifiers, including `budget-hard-cap`.
- **Why:** Provider adapters otherwise leak misspellings and raw-protocol assumptions into every consumer. Loose lifecycle/status events also create competing sources of truth during retry, cancellation and recovery.
- **Consequences:** Provider-specific terminal output/file-change details and richer raw stream shapes remain in `providerExtension` or evidence references until a follow-up schema version. Adapter implementers must normalize misspelling-free v1 payloads rather than passing arbitrary provider fields through normalized contracts.

## ADR-022: Canonical contracts are implemented in `godmode-types` and frozen for the next wave

- **Status:** accepted
- **Decision:** Shared wire/domain contracts live in `crates/types` (`godmode-types`). `godmode-core` owns domain composition, canonical transition enforcement, audit-hash helpers and cancellation handles; adapters may consume and enforce these contracts but must not redefine them. After the contract refactor lands, backend/provider/Git/frontend workers must report missing contract surface instead of creating parallel type plumbing.
- **Why:** the pre-contract scaffold had divergent Rust, documentation and frontend state/type shapes. Independent workers cannot safely build on ambiguous contracts.
- **Consequences:** Contract changes in the next wave require coordinator approval. Business behavior remains outside `godmode-types`; stores/providers compose the contracts in their own crates.

## ADR-023: Domain event journal sequence is writer-global, with aggregate identity explicit

- **Status:** accepted
- **Decision:** `EventEnvelope.sequence` is a writer-global local SQLite journal sequence assigned in commit order, not a per-aggregate sequence. `aggregateType` and `aggregateId` are required envelope fields, and `actor` is a structured object.
- **Why:** recovery, outbox processing and audit evidence need one unambiguous local ordering across interacting aggregates. Aggregate order can be derived by filtering the total order; aggregate versions remain entity versions.
- **Consequences:** The pre-existing event-envelope schema omitted required aggregate/actor fields and did not state sequence scope. The schema and example were corrected rather than introducing a second contract. Store implementations must assign sequence transactionally.

## ADR-024: The implementation uses `apps/web` and `crates/git` as concrete names

- **Status:** accepted
- **Decision:** The React/Tauri web UI remains at `apps/web`; architecture prose now uses that actual path instead of the older `apps/desktop` placeholder. The Git boundary crate is `crates/git` / `godmode-git`, replacing the scaffold-only `gitx` name.
- **Why:** implementation and forward planning already used `apps/web`; retaining two UI names caused needless contract drift. Aligning the Git crate with the architecture-owned `godmode-git` boundary avoids baking in a temporary scaffold name.
- **Consequences:** No runtime app rename occurred. Future frontend/package layout changes must update architecture and worker ownership documentation together.

## ADR-025: Post-freeze contract corrections preserve authority boundaries

- **Status:** accepted
- **Decision:** Cancellation uses one reason vocabulary across runtime/provider boundaries; task/turn/worker machines include only the minimal crash/race exits needed for P0; unpriced usage states carry null `costMicroUsd`; audit/event extension keys cannot overwrite canonical keys; permission requests bind approval to structured capability identity/scope rather than provider text; tasks/projects cannot be converted into actors.
- **Why:** independent review found that the first frozen contracts made budget-hard-cap cancellation, safe approval UX, reproducible audit hashing and budget accounting unimplementable or ambiguous.
- **Consequences:** These corrections are part of the canonical contract freeze. Future changes still require schema/example/Rust/docs updates in one atomic change.

## ADR-026: P0 composition resolves evidence ownership/retention and defers non-blocking contract extensions

- **Status:** accepted for composition; several sub-decisions explicitly deferred
- **Decision:** Local evidence persistence has one owner, `godmode-core::LocalEvidenceStore`; `godmode-git` and `godmode-runtime` retain compatibility facades that supply domain provenance but no longer duplicate redaction, atomic-write, hashing or retention behavior. P0 task evidence uses finite thirty-day retention rather than uncapped retention. The Tauri shell uses a non-null restrictive CSP before any real provider secret flow. Child-cancellation reason cascade propagation, provider-authoritative remote zero-cost representation, cross-provider token arithmetic pinning, cache/TTL-aware pricing, pausable continuations and structured tool/thinking request input are deferred because the P0 vertical slice executes one direct turn through the mock/local boundary and does not need those semantics to be truthful.
- **Why:** Duplicated evidence implementations were already diverging in ownership and identifier coverage, while uncapped local artifacts would make even a demo untrustworthy over time. The other proposals are real contract questions, but changing canonical contracts without multi-provider/continuation requirements would be speculative and would violate the coordinated contract-freeze process.
- **Consequences:** Runtime process evidence and Git evidence share one implementation and retention baseline. Direct turn cancellation already preserves exact reasons such as `user-cancel` and `budget-hard-cap`; parent/task/budget cascade semantics must be introduced with a coordinated contract/schema implementation when child execution exists. Remote zero cost, richer token arithmetic, TTL pricing, continuations and structured requests must remain explicit coordinator-approved contract work rather than adapter-local inventions.

## ADR-027: Provider onboarding persists selection, never readiness

- **Status:** accepted for the P0 Ollama onboarding slice
- **Decision:** Provider/model selection is project-scoped and durable in the existing project settings document. Inventory and health are probed live whenever the selection or inventory command runs; serialized selections hydrate after restart only as user intent, never as proof that an endpoint or model is still usable. Ollama is the always-registered local provider path, while the mock provider is explicit development/test machinery enabled only through `GODMODE_ENABLE_MOCK_PROVIDER` or direct test registry construction.
- **Why:** Provider reachability and model inventory are time-varying external facts. Persisting them as truth would make restarts look healthier than the machine really is, while an implicit mock fallback would fabricate provider success and undermine the real-provider onboarding goal.
- **Consequences:** The first-run UX must expose exact unavailable/no-model/malformed states and require an explicit usable selection before dispatch. Project settings now carry non-secret provider selection metadata; endpoint configuration remains environment/explicit configuration rather than credential storage. A future user-level default can layer on this seam without changing the honesty rule.
