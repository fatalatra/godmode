# godmode architecture

This document defines the system architecture for godmode, an independent local-first AI coding control plane. It is architecture guidance, not implementation code. The design optimizes for fast direct model access, trustworthy isolated execution, reviewable outcomes, transparent cost, and long-term extensibility without requiring a cloud service. `docs/ORCHESTRATION.md` defines the operational task/worker model that uses these boundaries.

## 1. Architectural principles

1. **Local-first by construction.** All project state, orchestration state, provider usage, artifacts and audit records are usable offline and stored locally by default. Cloud sync is an optional replication layer, never a prerequisite.
2. **Fast path stays direct.** Model traffic streams directly from the app process to the configured provider endpoint. There is no mandatory proxy, queue service, or remote control plane in the generation path.
3. **Rust owns correctness-critical orchestration.** Provider streaming, cancellation, process control, Git/worktree operations, indexing, cost metering and durable state transitions live in Rust crates.
4. **The frontend owns interaction density.** React/TypeScript renders complex workbench surfaces inside Tauri, but it does not own authoritative task or worker state.
5. **State transitions are durable and transactional.** SQLite records the current state plus an append-only event journal. A mutation and its emitted events commit in one transaction.
6. **Every effect is reviewable.** Work happens in explicit tasks, isolated worktrees and worker sessions. Diffs, commands, checks, screenshots, logs and cost attach to result evidence.
7. **Extensibility is capability-based.** Tools, plugins, skills, MCP servers and reverse-engineering integrations receive narrow auditable capabilities rather than implicit ambient authority.

## 2. System shape

```mermaid
flowchart LR
    subgraph Desktop["Tauri desktop shell"]
        UI["React/TypeScript workbench\n(apps/web)"]
        Shell["godmode-tauri\nthin native shell"]
    end

    subgraph CoreProc["godmode core process"]
        API["godmode-api\ntransport-neutral commands/events"]
        App["godmode-app\ncomposition root"]
        Orch["godmode-orchestrator\nDAG scheduler + recovery"]
        Domain["godmode-core\ndomain, ports, state machines"]

        Store["godmode-store\nSQLite + journal"]
        Providers["godmode-providers\ndirect streaming clients"]
        Runtime["godmode-runtime\nprocesses, PTYs, CLI agents"]
        Git["godmode-git\nrepos, worktrees, diffs"]
        Indexer["godmode-indexer\nscan/watch/tree-sitter"]
        Memory["godmode-memory\nrecall + compaction support"]
        Cost["godmode-cost\npricing + budgets"]
        Plugin["godmode-plugin\nmanifests + capability host"]
    end

    UI -->|typed commands/events| Shell
    Shell --> API
    API --> App
    App --> Orch
    Orch --> Domain
    Store --> Domain
    Providers --> Domain
    Runtime --> Domain
    Git --> Domain
    Indexer --> Domain
    Memory --> Domain
    Cost --> Domain
    Plugin --> Domain

    Providers -->|HTTPS/SSE direct| ModelProviders["OpenRouter / Ollama / other model providers"]
    Runtime --> Processes["agent CLIs, terminals, tests, browser tooling"]
    Git --> Repos["local Git repositories and worktrees"]
    Store --> SQLite[("local SQLite database")]
```

The arrows in the crate diagram mean **depends on**. Adapter crates depend inward on `godmode-core` ports; `godmode-core` never depends on adapters. `godmode-app` is the only composition root that knows all concrete crates.

## 3. Crate boundaries and dependency direction

### 3.1 Workspace crates

| Crate/package | Responsibility | May depend on | Must not contain |
|---|---|---|---|
| `godmode-types` | Shared IDs, time types, error envelopes, command/event DTOs, artifact kinds, capability names and versioned wire schemas. | Rust std/serde-style foundations only | Business rules, SQLite, HTTP, process or Git logic |
| `godmode-core` | Domain entities, use-case ports, validation, state machines, transaction rules, authorization decisions and domain errors. | `godmode-types` | Concrete SQLite/HTTP/Git/process implementations, UI concepts |
| `godmode-orchestrator` | Task DAG scheduling, worker assignment, leases, delegation policy, review gates, cancellation cascade, escalation routing and crash reconciliation. | `godmode-core`, `godmode-types` | Provider protocol details, UI state, direct SQL |
| `godmode-store` | SQLite migrations, relational repositories, append-only event journal, projections, transactional outbox/inbox, local backup/export. | `godmode-core`, `godmode-types` | Scheduling policy, provider logic |
| `godmode-providers` | Direct provider clients, streaming protocol normalization, connection pooling, retries, cancellation, provider authentication and rate-limit handling. | `godmode-core`, `godmode-types` | Task ownership, durable orchestration policy |
| `godmode-runtime` | Managed processes, PTYs, terminal sessions, CLI-agent adapters, browser/tool execution, process groups, output capture and graceful/forced shutdown. | `godmode-core`, `godmode-types` | DAG policy, Git conflict policy |
| `godmode-git` | Repository discovery, worktree provisioning/cleanup, checkpoints, diffs, branches, merge/conflict inspection and Git safety checks. | `godmode-core`, `godmode-types` | Agent reasoning or UI diff rendering |
| `godmode-indexer` | Ignore-aware scanning, file watching, language parsing, symbol indexes, embeddings/index metadata where local, and query ports for agents. | `godmode-core`, `godmode-types` | Orchestration decisions |
| `godmode-memory` | Durable project memory, episodic task memory, compaction artifacts, retrieval ranking and memory redaction hooks. | `godmode-core`, `godmode-types` | Authoritative task state |
| `godmode-cost` | Pricing catalog versions, token/cost normalization, budget checks, aggregation projections and latency/cost reporting. | `godmode-core`, `godmode-types` | Provider-specific HTTP machinery |
| `godmode-plugin` | Plugin/tool/skill manifest loading, compatibility checks, capability grants, sandbox boundaries and lifecycle hooks. MCP client/server integration adapters belong here or in a child module. | `godmode-core`, `godmode-types` | Unrestricted host access |
| `godmode-api` | Transport-neutral command/query/event API, request validation, authentication/authorization hooks, event subscription topics and API versioning. | `godmode-core`, `godmode-orchestrator`, `godmode-types` | SQLite or provider implementation details |
| `godmode-server` | Optional Axum loopback HTTP/WebSocket server exposing `godmode-api` for headless control, automation and future remote access. | `godmode-api`, `godmode-app` | A second source of domain truth |
| `godmode-app` | Composition root: construct adapters, run migrations, wire ports, start recovery and expose an application service facade. | All concrete Rust crates | Business rules beyond wiring/configuration |
| `godmode-tauri` (`src-tauri`) | Tauri 2 shell, native windows/menus/notifications, command bridges, secure shell integration and lifecycle management. | `godmode-api`, `godmode-app`, `godmode-types` | Duplicated domain logic |
| `apps/web` | React/TypeScript workspace UI, editors, task/diff/terminal/browser surfaces, keyboard navigation and themes. | Generated/versioned contracts only | Authoritative orchestration state or provider secrets |
| `packages/contracts` | Generated TypeScript types and JSON-schema artifacts derived from versioned Rust DTO/event definitions. | Schema definitions | Hand-maintained copies that can drift |

### 3.2 Dependency rules

```mermaid
flowchart BT
    types[godmode-types]
    core[godmode-core]
    orch[godmode-orchestrator]
    adapters["adapters: store/providers/runtime/git/indexer/memory/cost/plugin"]
    api[godmode-api]
    app[godmode-app]
    server[godmode-server]
    tauri[godmode-tauri]
    ui[apps/web]

    core --> types
    orch --> core
    adapters --> core
    api --> orch
    api --> core
    app --> api
    app --> orch
    app --> adapters
    server --> app
    tauri --> app
    ui --> contracts["packages/contracts"]
```

Rules:

- `godmode-core` is the innermost domain crate. It defines ports such as `ProviderStreamPort`, `RuntimePort`, `GitPort`, `StorePort`, `IndexPort`, `MemoryPort` and `CostPort` as traits or narrow interfaces.
- Adapters implement those ports. They must not depend on `godmode-orchestrator`; the orchestrator calls them only through core ports. This prevents scheduling policy from being embedded in adapters and prevents circular dependencies.
- `godmode-api` exposes use cases, not table rows. It converts internal errors into redacted error envelopes and emits versioned events.
- `godmode-app` wires concrete implementations and configuration. Tests can compose a different application instance using in-memory or temporary adapters.
- `apps/web` never imports Rust internals. It consumes generated contracts and typed events. If Tauri commands and the optional Axum server differ in transport, their payloads remain identical.
- Crate visibility should enforce these boundaries. Cross-crate types are re-exported deliberately rather than leaking implementation types.

### 3.3 Implementation ecosystem anchors

These are implementation anchors, not a substitute for the boundaries above. Each remains hidden inside the owning crate so it can be replaced if operational evidence disproves the choice.

| Area | Initial ecosystem direction | Why it fits |
|---|---|---|
| Async orchestration | Tokio | Mature async runtime for cancellation-aware tasks, timers, process supervision and bounded channels |
| Optional local server | Axum | Fits Tokio and exposes HTTP/WebSocket without becoming the primary product dependency |
| SQLite access | `rusqlite` behind `godmode-store`, with blocking work isolated on a dedicated writer/reader execution strategy | Gives precise transaction control for the relational state + event journal; async interfaces remain at the port boundary |
| Provider HTTP | `reqwest` streaming HTTP with rustls where practical | Mature streaming/client pooling while keeping TLS and proxy behavior explicit |
| File scanning/watching | `ignore` crate semantics for scanning plus `notify` filesystem events | Matches repository semantics and avoids indexing ignored build artifacts/secrets by default |
| Parsing/indexing | tree-sitter grammars where available | Incremental local parsing without requiring a language server for every language |
| OS secrets | `keyring` platform keychain access behind a secret-store port | Keeps key material out of SQLite while allowing platform-specific fallbacks |
| Git | mature Git library/binding or narrow Git CLI adapter behind `godmode-git` | Exact choice is deliberately deferred to the worktree spike in ADR-018 |

### 3.4 API and frontend contract

The API is split into commands, queries and events:

- **Commands** are intent-changing requests such as `CreateTask`, `StartWorker`, `CancelTask`, `GrantCapability`, `RestoreCheckpoint` or `ApproveReviewGate`.
- **Queries** are read models such as `GetTaskGraph`, `GetThreadTimeline`, `GetUsageSummary`, `GetWorktreeDiff` and `SearchIndex`.
- **Events** are immutable facts such as `TaskQueued`, `WorkerStarted`, `TurnDelta`, `ArtifactRecorded`, `ReviewGatePassed` and `UsageRecorded`.

Contract requirements:

1. Every schema carries `schema_version` and every event carries `event_id`, `sequence`, `aggregate_type`, `aggregate_id`, `occurred_at` and `causation_id` where applicable.
2. TypeScript types are generated from the Rust/versioned schema source into `packages/contracts`; hand-edited parallel types are disallowed.
3. UI realtime updates use event topics such as `thread:{id}`, `task:{id}`, `project:{id}` and `usage:{project_id}` rather than polling database-shaped objects.
4. Large payloads (logs, diffs, screenshots) are referenced by artifact ID and fetched through artifact queries, not embedded in high-frequency events.
5. Tauri commands/events are the primary desktop transport. `godmode-server` exposes the same contract over loopback WebSocket/HTTP for CLI automation and future non-Tauri surfaces. The server binds to loopback by default, uses an unguessable per-user/per-session token, and requires explicit user configuration plus stronger authentication before any non-loopback bind.

## 4. Local-first persistence architecture

### 4.1 Hybrid relational state + event journal

godmode uses SQLite in WAL mode as the local system of record. It does not use pure event sourcing for every read model. Instead:

- relational tables hold current state optimized for local queries;
- an append-only `domain_events` journal records facts and causality;
- a mutation and its events commit in the same SQLite transaction;
- projections for expensive views can be rebuilt from the journal;
- the journal is the foundation for crash recovery, audit, diagnostics and optional sync.

SQLite concurrency rule: one owned write connection serializes writes, with bounded retry for `SQLITE_BUSY`; read connections can be parallel. Long-running work such as file indexing or provider streaming must not hold a write transaction open.

### 4.2 Core entity model

```mermaid
erDiagram
    PROJECTS ||--o{ THREADS : has
    PROJECTS ||--o{ TASKS : owns
    PROJECTS ||--o{ WORKTREES : isolates
    THREADS ||--o{ TURNS : contains
    THREADS ||--o{ TASKS : originates
    TASKS ||--o{ TASK_EDGES : participates
    TASKS ||--o{ WORKERS : executed_by
    TASKS ||--o{ CHECKPOINTS : protected_by
    TASKS ||--o{ ARTIFACTS : produces
    TASKS ||--o{ USAGE_EVENTS : meters
    AGENTS ||--o{ WORKERS : instantiated_as
    PROVIDER_ACCOUNTS ||--o{ PROVIDER_MODELS : exposes
    PROVIDER_ACCOUNTS ||--o{ PROVIDER_SESSIONS : authenticates
    PROVIDER_SESSIONS ||--o{ TURNS : serves
    PROVIDER_SESSIONS ||--o{ USAGE_EVENTS : bills
    WORKTREES ||--o{ CHECKPOINTS : snapshots
    WORKERS ||--o{ ARTIFACTS : emits
```

Important relationship semantics:

- A **project** is a local repository/workspace registered with godmode.
- A **thread** is a durable user conversation/control surface. It may originate zero or more tasks.
- A **task** is one owned line of work. It is the unit of isolation, scheduling, cost attribution, review and delivery.
- A **turn** is one model interaction or assistant response cycle within a thread or worker execution.
- A **provider account** represents user-controlled credentials/configuration for one provider endpoint. Secrets are referenced, not stored.
- A **provider session** is a reusable logical connection/session scoped to account + model + runtime kind.
- An **agent** is a versioned role/persona/capability definition. A **worker** is a live or historical execution instance of an agent assigned to a task.
- A **worktree** is an execution environment. At most one mutable task owns a worktree at a time.
- A **checkpoint** is a restorable Git or patch snapshot created before risky mutation.
- An **artifact** is immutable evidence: diff, patch, log, test output, screenshot, trace, browser capture or result manifest.
- A **usage event** is the atomic cost/latency accounting record for one provider attempt.

Actors are represented as structured identities such as `user:<id>`, `agent:<id>`, `worker:<id>`, `plugin:<id>` or `system`. The local product does not require a cloud user table; future team sync can map these stable actor identities to organization principals without rewriting local history.

### 4.3 Schema skeleton

The exact SQL belongs in migrations, but these tables define the intended shape. IDs are UUIDv7 text values; monotonic ordering inside the database uses integer sequences. Timestamps are UTC RFC3339 or integer milliseconds, chosen consistently in migrations. JSON columns must have versioned schemas.

```sql
CREATE TABLE projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  root_path TEXT NOT NULL UNIQUE,
  default_branch TEXT NOT NULL,
  settings_json TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  archived_at INTEGER
);

CREATE TABLE threads (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  title TEXT NOT NULL,
  status TEXT NOT NULL, -- active | archived
  created_by_actor TEXT NOT NULL, -- user:<id> | agent:<id> | system
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE tasks (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  thread_id TEXT REFERENCES threads(id),
  parent_task_id TEXT REFERENCES tasks(id),
  title TEXT NOT NULL,
  instructions TEXT NOT NULL,
  status TEXT NOT NULL,             -- state machine in section 4.4
  priority INTEGER NOT NULL DEFAULT 0,
  isolation_mode TEXT NOT NULL,     -- worktree | readonly | shared_checked
  worktree_id TEXT REFERENCES worktrees(id),
  active_worker_id TEXT REFERENCES workers(id),
  attempt INTEGER NOT NULL DEFAULT 0,
  review_policy_json TEXT NOT NULL,
  budget_policy_json TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  version INTEGER NOT NULL          -- optimistic concurrency
);

CREATE TABLE task_edges (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  predecessor_task_id TEXT NOT NULL REFERENCES tasks(id),
  successor_task_id TEXT NOT NULL REFERENCES tasks(id),
  kind TEXT NOT NULL,               -- blocks | informs | reviews
  created_at INTEGER NOT NULL,
  CHECK (predecessor_task_id <> successor_task_id),
  UNIQUE(predecessor_task_id, successor_task_id, kind)
);

CREATE TABLE turns (
  id TEXT PRIMARY KEY,
  thread_id TEXT REFERENCES threads(id),
  task_id TEXT REFERENCES tasks(id),
  worker_id TEXT REFERENCES workers(id),
  provider_session_id TEXT REFERENCES provider_sessions(id),
  actor_kind TEXT NOT NULL,          -- user | agent | system
  actor_id TEXT NOT NULL,
  status TEXT NOT NULL,
  sequence INTEGER NOT NULL,
  input_artifact_id TEXT REFERENCES artifacts(id),
  output_artifact_id TEXT REFERENCES artifacts(id),
  cancellation_reason TEXT,
  started_at INTEGER,
  finished_at INTEGER
);

CREATE TABLE provider_accounts (
  id TEXT PRIMARY KEY,
  provider TEXT NOT NULL,            -- openrouter | ollama | other extension key
  label TEXT NOT NULL,
  base_url TEXT NOT NULL,
  secret_ref TEXT,                   -- keychain reference; never a secret value
  enabled INTEGER NOT NULL,
  metadata_json TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE provider_models (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES provider_accounts(id),
  provider_model_id TEXT NOT NULL,
  display_name TEXT NOT NULL,
  capabilities_json TEXT NOT NULL,
  pricing_version TEXT,
  enabled INTEGER NOT NULL,
  UNIQUE(account_id, provider_model_id)
);

CREATE TABLE provider_sessions (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES provider_accounts(id),
  provider_model_id TEXT NOT NULL REFERENCES provider_models(id),
  runtime_kind TEXT NOT NULL,        -- direct_http | cli_agent | local_server
  external_session_id TEXT,
  status TEXT NOT NULL,
  opened_at INTEGER NOT NULL,
  last_used_at INTEGER,
  closed_at INTEGER
);

CREATE TABLE agents (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  role TEXT NOT NULL,                -- planner | implementer | reviewer | security | researcher | assistant | custom
  instructions_ref TEXT NOT NULL,    -- versioned skill/prompt artifact reference
  capability_policy_json TEXT NOT NULL,
  model_policy_json TEXT NOT NULL,
  version INTEGER NOT NULL,
  enabled INTEGER NOT NULL
);

CREATE TABLE workers (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES tasks(id),
  agent_id TEXT NOT NULL REFERENCES agents(id),
  runtime_session_id TEXT,
  status TEXT NOT NULL,
  isolation_mode TEXT NOT NULL,
  lease_expires_at INTEGER,
  heartbeat_at INTEGER,
  started_at INTEGER,
  finished_at INTEGER,
  exit_summary TEXT
);

CREATE TABLE worktrees (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  path TEXT NOT NULL UNIQUE,
  branch TEXT NOT NULL,
  base_revision TEXT NOT NULL,
  owner_task_id TEXT UNIQUE REFERENCES tasks(id),
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  removed_at INTEGER,
  UNIQUE(project_id, branch)
);

CREATE TABLE checkpoints (
  id TEXT PRIMARY KEY,
  worktree_id TEXT NOT NULL REFERENCES worktrees(id),
  task_id TEXT REFERENCES tasks(id),
  kind TEXT NOT NULL,                -- commit | patch | stash_ref
  revision TEXT,
  patch_artifact_id TEXT REFERENCES artifacts(id),
  status TEXT NOT NULL,
  reason TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE artifacts (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  task_id TEXT REFERENCES tasks(id),
  turn_id TEXT REFERENCES turns(id),
  worker_id TEXT REFERENCES workers(id),
  kind TEXT NOT NULL,                -- diff | patch | log | check | screenshot | trace | manifest | memory | other
  path TEXT NOT NULL,
  sha256 TEXT NOT NULL,
  media_type TEXT NOT NULL,
  title TEXT NOT NULL,
  metadata_json TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE usage_events (
  id TEXT PRIMARY KEY,
  provider_session_id TEXT REFERENCES provider_sessions(id),
  turn_id TEXT REFERENCES turns(id),
  task_id TEXT REFERENCES tasks(id),
  account_id TEXT REFERENCES provider_accounts(id),
  model TEXT NOT NULL,
  attempt INTEGER NOT NULL,
  input_tokens INTEGER,
  output_tokens INTEGER,
  cached_input_tokens INTEGER,
  cost_micro_usd INTEGER,
  cost_status TEXT NOT NULL,         -- reported | estimated | unknown | subscription | quota
  pricing_version TEXT,
  connect_ms INTEGER,
  connection_reused INTEGER,
  ttft_ms INTEGER,
  total_ms INTEGER,
  status TEXT NOT NULL,              -- completed | failed | cancelled
  idempotency_key TEXT NOT NULL UNIQUE,
  created_at INTEGER NOT NULL
);

CREATE TABLE domain_events (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  schema_version INTEGER NOT NULL,
  aggregate_type TEXT NOT NULL,
  aggregate_id TEXT NOT NULL,
  event_type TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  causation_id TEXT,
  correlation_id TEXT,
  occurred_at INTEGER NOT NULL
);

CREATE TABLE audit_log (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  actor TEXT NOT NULL,
  action TEXT NOT NULL,
  target_type TEXT NOT NULL,
  target_id TEXT NOT NULL,
  decision TEXT NOT NULL,            -- allowed | denied | approval_required
  reason TEXT NOT NULL,
  prev_hash TEXT NOT NULL,
  entry_hash TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE review_gates (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES tasks(id),
  kind TEXT NOT NULL,                -- verification | code_review | security_review | human_approval
  status TEXT NOT NULL,              -- pending | running | passed | failed | waived | cancelled
  required INTEGER NOT NULL,
  review_task_id TEXT REFERENCES tasks(id),
  reviewer_worker_id TEXT REFERENCES workers(id),
  decision_artifact_id TEXT REFERENCES artifacts(id),
  decision_summary TEXT,
  created_at INTEGER NOT NULL,
  completed_at INTEGER
);

CREATE TABLE escalations (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES tasks(id),
  worker_id TEXT REFERENCES workers(id),
  kind TEXT NOT NULL,                -- input-needed | permission-needed | conflict-detected | budget-exceeded | review-failed | recovery-decision
  status TEXT NOT NULL,              -- open | answered | applied | superseded | cancelled
  question TEXT NOT NULL,
  options_json TEXT NOT NULL,
  answer TEXT,
  answer_actor TEXT,
  created_at INTEGER NOT NULL,
  resolved_at INTEGER
);

CREATE TABLE capability_grants (
  id TEXT PRIMARY KEY,
  subject_type TEXT NOT NULL,        -- user | agent | worker | plugin | task | project (subject, not actor)
  subject_id TEXT NOT NULL,
  capability TEXT NOT NULL,
  scope_json TEXT NOT NULL,
  status TEXT NOT NULL,              -- pending | active | denied | revoked | expired
  requested_by TEXT NOT NULL,
  approved_by TEXT,
  approval_evidence_artifact_id TEXT REFERENCES artifacts(id),
  expires_at INTEGER,
  created_at INTEGER NOT NULL,
  revoked_at INTEGER
);

CREATE TABLE operation_journal (
  id TEXT PRIMARY KEY,
  task_id TEXT REFERENCES tasks(id),
  worker_id TEXT REFERENCES workers(id),
  operation_type TEXT NOT NULL,
  status TEXT NOT NULL,              -- planned | dispatched | completed | failed | cancelled
  idempotency_key TEXT NOT NULL UNIQUE,
  request_artifact_id TEXT REFERENCES artifacts(id),
  result_artifact_id TEXT REFERENCES artifacts(id),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
```

Additional local tables are expected for:

- `orchestration_messages` for user/worker question and reply history beyond escalation state;
- `memory_items` and `memory_links` for local memory;
- `index_snapshots`, `indexed_files` and `symbols` for index metadata;
- `plugin_installations`, `plugin_capabilities` and `plugin_runs` for extensibility.

### 4.4 State machines

The stored status strings below are canonical for the central execution objects. Adapters may expose richer temporary detail, but durable transitions use these values. Review-gate and escalation state machines are defined with the operational model in `docs/ORCHESTRATION.md`.

#### Task status

```mermaid
stateDiagram-v2
    [*] --> draft
    draft --> queued
    queued --> provisioning: worker lease acquired
    queued --> failed: crash/rejection before dispatch
    provisioning --> running: worktree/runtime ready
    running --> blocked: needs input/permission
    blocked --> running: answer or grant received
    blocked --> failed: unrecoverable wait/escalation failure
    running --> review_pending: implementation finished
    review_pending --> changes_requested: any required gate fails
    review_pending --> failed: result persistence/evaluation failure
    changes_requested --> queued: repair work accepted
    review_pending --> completed: required gates passed
    running --> failed: unrecoverable error
    queued --> cancelled
    provisioning --> cancelled
    running --> cancelled
    blocked --> cancelled
    review_pending --> cancelled
    changes_requested --> cancelled
    failed --> queued: explicit new attempt
```

Invariants:

- `provisioning` implies exactly one non-expired active worker lease and incomplete worktree/runtime preparation.
- `running` implies exactly one non-expired active worker lease and a ready execution environment.
- `review_pending` implies a result manifest artifact exists, even if some evidence is marked missing/failed.
- `completed`, `failed` and `cancelled` are terminal for the current attempt; retry increments `attempt` and starts a new worker lineage.
- If cancellation and completion race, the first successful durable transition out of an active state wins; the race and losing request are recorded in the event payload.

#### Worker status

```mermaid
stateDiagram-v2
    [*] --> created
    created --> starting
    starting --> running
    running --> waiting_input: escalation/question
    waiting_input --> running: reply received
    running --> completing: worker reported result
    completing --> completed: manifest persisted
    created --> stopping: cancel
    starting --> stopping: cancel
    running --> stopping: cancel
    waiting_input --> stopping: cancel
    completing --> stopping: cancel before final persist
    stopping --> cancelled
    stopping --> lost: contact lost during shutdown
    starting --> lost: heartbeat/lease lost
    running --> lost
    waiting_input --> lost
    completing --> lost
    lost --> failed
    stopping --> failed: cleanup failure
```

#### Turn status

```mermaid
stateDiagram-v2
    [*] --> created
    created --> queued
    created --> cancelled: crash/cancel before dispatch
    created --> failed: crash before dispatch
    queued --> streaming
    streaming --> finalizing
    finalizing --> completed
    queued --> cancelled
    streaming --> cancelling: cancel requested
    finalizing --> cancelling: cancel before commit
    cancelling --> completed: completion won finalization race
    cancelling --> cancelled
    queued --> failed
    streaming --> failed
    finalizing --> failed
    cancelling --> failed: cancellation cleanup failed
```

#### Provider session status

```mermaid
stateDiagram-v2
    [*] --> connecting
    connecting --> ready
    ready --> degraded: retryable failures/rate limits
    degraded --> ready: healthy request
    ready --> closing
    degraded --> closing
    closing --> closed
    connecting --> failed
    degraded --> failed: unrecoverable auth/protocol failure
```

#### Checkpoint status

```mermaid
stateDiagram-v2
    [*] --> creating
    creating --> active
    active --> restoring
    restoring --> restored
    active --> superseded: newer checkpoint exists
    active --> discarded: retention policy/manual cleanup
    creating --> failed
    restoring --> failed
```

## 5. Fast provider access architecture

### 5.1 Design goals

The provider fast path must make the product feel immediate:

- direct HTTPS/SSE/chunked streaming to provider endpoints;
- persistent connection pools keyed by `(account_id, base_url, protocol)`;
- parallel independent model calls constrained by explicit provider/account/model limits;
- cancellation propagated to the in-flight network request, not merely ignored in the UI;
- cost and latency visible while work is running;
- retries that never repeat an effectful operation ambiguously.

### 5.2 Streaming flow

```mermaid
sequenceDiagram
    participant UI as React workbench
    participant API as godmode-api
    participant Core as godmode-core use case
    participant Cost as godmode-cost
    participant Prov as godmode-providers
    participant Store as godmode-store
    participant Ext as provider endpoint

    UI->>API: SendTurn(command, thread/task, model)
    API->>Core: validate + authorize
    Core->>Store: create turn + TurnCreated event (same tx)
    Core->>Cost: reserve/check budget estimate
    Core->>Prov: stream_turn(request, cancel_token, attempt)
    Prov->>Ext: direct HTTPS streaming request
    Ext-->>Prov: token/event chunks
    Prov-->>Core: normalized ProviderEvent stream
    Core-->>UI: TurnDelta events (in-memory broadcast)
    Core->>Store: batched transcript persistence (same tx as events)
    Ext-->>Prov: final usage/metadata
    Prov-->>Core: ProviderCompleted
    Core->>Store: final output artifact + usage event + TurnCompleted
    Core-->>UI: TurnCompleted + UsageRecorded
```

High-frequency token deltas are broadcast in memory immediately but persisted in batches (for example every 200-500 ms, every size threshold, and at completion). This keeps rendering responsive without turning every token into a SQLite transaction. The canonical transcript is reconstructed from ordered turn events and stored as an artifact or compacted transcript column when complete.

### 5.3 Normalized provider events

Provider-specific adapters normalize protocols into a small event vocabulary:

- `message_start`, `message_delta`, `message_end`;
- `tool_call_start`, `tool_call_delta`, `tool_call_end`;
- `reasoning_delta` where exposed and permitted;
- nonterminal `lifecycle`, `permission_request`, `usage_update`, `quota_update`, `rate_limit_update`, `provider_status` and `warning` events;
- terminal `error`, `cancelled` and `completed` events.

The normalized stream preserves provider-specific metadata in versioned extension fields. It does not lose information needed for cost or debugging, but the rest of the system is not allowed to branch on raw provider payload shape. Nonterminal lifecycle/status/quota events never duplicate terminal truth: a turn is terminal only when exactly one `completed`, `error` or `cancelled` event is recorded. `permission_request` is a control request whose authority object is structured `capabilityId` plus structured `scopeSummary`; `operation` and `approvalPrompt` are display-only untrusted text and must never be the object approved. Durable cancellation reasons use hyphenated identifiers, including `budget-hard-cap`; the vague legacy value `budget` is invalid.

### 5.4 Cancellation semantics

Every turn receives a cancellation token scoped to task/worker/thread:

1. UI or orchestrator calls `CancelTurn`, `CancelWorker` or `CancelTask` with the canonical reason vocabulary (`user-cancel`, `budget-hard-cap`, `timeout`, `shutdown`, `provider-error` or `unknown`).
2. The durable command records a cancellation requested event before waking runtime components.
3. The shared token handle snapshots state as `active -> cancel-requested -> cancelling -> cancelled` (or `completed`/`expired` where applicable) and carries that reason across provider/runtime boundaries; unknown is a fallback, not a license to erase a known reason.
4. Token generation is registry-owned. Initial registration normally uses generation 1; crash recovery re-registering the same logical target must persist last generation + 1 so stale handles cannot be confused with live ones.
5. The provider adapter cancels the in-flight HTTP request/stream using the token; dropping UI interest alone is not sufficient.
6. Runtime adapters stop process groups cooperatively, then forcefully after a bounded grace period.
7. Partial output is retained as an artifact and marked `cancelled`; it is not silently presented as complete.
8. Final usage is recorded if the provider reports it; otherwise an estimated/unknown usage event records the cancelled attempt.

### 5.5 Parallelism, backpressure and fairness

- Independent calls run in parallel through Tokio tasks.
- A semaphore per provider account/model enforces configured concurrency and rate limits.
- A global scheduler budget prevents a fan-out of cheap calls from starving interactive turns.
- Streams apply backpressure at the UI/event-bus boundary; unbounded channels are forbidden.
- Interactive user turns receive priority over background indexing/research calls.

### 5.6 Retry and duplicate-effect safety

Retries are classified by operation type.

| Operation class | Examples | Retry rule |
|---|---|---|
| Pure generation before bytes are emitted | connect timeout, HTTP 5xx before response body | Safe to retry with backoff/jitter; record a new attempt |
| Pure generation after partial stream | connection reset after token deltas | Do not silently concatenate a duplicate response. Start a new attempt, preserve partial output, and make the retry explicit in the transcript |
| Rate limited | HTTP 429 or provider-equivalent | Honor retry-after where present; use exponential backoff with jitter and a deadline |
| Auth/validation | 401/403/400 schema errors | Do not retry automatically except one credential refresh if supported |
| Effectful tool/runtime operation | shell command, file write, Git mutation, browser action | Never auto-retry after dispatch unless the operation is journaled with an idempotency key and can be reconciled exactly |

The idempotency key for provider accounting is stable per logical turn attempt, for example `turn:<turn_id>:attempt:<n>`. `usage_events.idempotency_key` is unique so duplicated provider callbacks or crash replays cannot double-count cost. Effectful runtime operations use `operation_journal` entries with states `planned`, `dispatched`, `completed`, `failed`, `cancelled` and a deterministic operation ID. Crash recovery inspects the journal before deciding whether an operation can be retried or must be treated as unknown and escalated.

### 5.7 Latency and cost metering

Each provider attempt records:

- connection acquisition time and whether the connection was reused;
- time to first byte/token (`ttft_ms`);
- total stream duration (`total_ms`);
- completion/cancellation/failure status;
- input/output/cached token counts when reported;
- reported or estimated cost in integer micro-USD when available, with explicit unknown/subscription/quota states otherwise;
- pricing catalog version used for the calculation.

Local inference such as Ollama has no vendor per-token charge. P0 maps that fact to `costMicroUsd: 0`, `costStatus: reported` and pricing version `local-no-vendor-charge/v1`: zero direct vendor cost is an authoritative product pricing fact, not an estimate. Hardware/power/resource cost is not monetary provider spend and remains outside `costMicroUsd`; UI may show resource/latency metadata separately.

`godmode-cost` maintains per-task, per-thread, per-project and per-account projections. UI warnings are driven by budgets, but hard enforcement happens in `godmode-core`: preflight rejection before dispatch when the estimated next turn cannot fit, plus real mid-stream cancellation when accumulated reported/estimated usage reaches a hard cap. Continuation is a new linked turn, never a silent resume. Provider-reported usage is authoritative when present; otherwise cost is marked `estimated` when a pricing model exists or `unknown`/`subscription`/`quota` when monetary precision is unavailable. In those unpriced states `costMicroUsd` must be null so subscription/quota consumption cannot be double-counted as budget spend. Local providers may have zero direct monetary cost but still record latency and resource metadata.

## 6. Runtime, Git and indexing architecture

### 6.1 Runtime execution boundary

`godmode-runtime` owns process groups, PTYs and CLI-agent integrations. The orchestrator describes *what* may run and with which capabilities; runtime decides *how* to start, supervise and stop it.

Key rules:

- every process belongs to a runtime session and process group so cancellation does not leak children;
- stdout/stderr are streamed as artifacts/events with bounded buffers and redaction hooks;
- terminal state is reconstructible from session metadata and logs;
- CLI agents such as Claude Code or Codex are adapters behind the same worker/runtime contract, but their internal session IDs are stored in `provider_sessions.external_session_id` or runtime metadata as appropriate;
- the host shell environment is filtered and explicitly configured; secrets are not copied into logs or artifacts.

### 6.2 Git/worktree boundary

`godmode-git` owns repository operations and exposes intent-level methods: provision worktree, create checkpoint, compute diff, inspect conflicts, prepare merge/delivery and cleanup. The orchestrator never shells out to Git directly.

Worktree policy:

- mutable tasks receive a dedicated worktree and branch, normally `godmode/task-<task-id>`;
- `worktrees.owner_task_id` is unique and protected by a transaction/lease;
- read-only research tasks may use a shared snapshot or read-only checkout;
- destructive operations (`reset --hard`, force-push, branch deletion, worktree removal) require checkpoints and capability grants;
- diffs are computed against the task base revision and recorded as artifacts before review.

The exact Git library choice is isolated behind this crate boundary. The initial implementation should use a mature maintained Git binding/library and may shell out to the user’s Git binary for narrowly defined porcelain gaps; that implementation detail must not leak into orchestration.

### 6.3 Indexer boundary

The indexer is a correctness and speed dependency for agents, but it is not authoritative project state. It should:

- scan ignore-aware (respecting `.gitignore` and project excludes);
- apply a sensitive-file denylist (for example `.env`, private keys and credential files) before content indexing; index metadata only unless the user grants an explicit purpose-scoped capability;
- use a file watcher with generation numbers to avoid stale updates;
- parse languages incrementally with tree-sitter where grammars exist;
- store file hashes, symbols, references and diagnostics as rebuildable projections;
- expose query ports such as symbol lookup, related files, semantic-ish search and repository map;
- never block provider streaming or task cancellation on index completion.

Index corruption is recoverable by rebuilding from the project filesystem and does not count as user data loss.

### 6.4 Memory boundary

Memory is a curated, inspectable local assistant context layer. It is not a hidden prompt accumulation bucket.

Memory records should include provenance (`task_id`, `turn_id`, artifact or user source), scope (`project`, `repo`, `global`), kind (`decision`, `convention`, `failure`, `preference`, `summary`) and redaction status. Recall is ranked by relevance, recency and explicit pinning. Compaction writes a versioned summary artifact instead of overwriting the underlying evidence.

## 7. Error handling architecture

Errors cross crate boundaries as redacted structured envelopes, not opaque strings:

```json
{
  "schemaVersion": 1,
  "code": "rate-limited",
  "kind": "provider",
  "message": "The selected provider rate limit was reached.",
  "retryable": true,
  "retryAfterMs": 1200,
  "operationId": "optional-op-id",
  "evidenceRefs": [],
  "causedBy": ["provider.response"]
}
```

Canonical kinds: `user`, `permission`, `provider`, `runtime`, `git`, `storage`, `index`, `plugin`, `orchestration`, `validation`, `internal`.

Rules:

- Preserve cause chains internally, but redact secrets, tokens and sensitive paths at API/event/log boundaries.
- Retryability is part of the error contract; adapters must not hide it.
- User-facing errors include the next safe action where possible (`retry`, `choose another model`, `grant permission`, `restore checkpoint`).
- Internal panics in a worker/runtime adapter must not corrupt durable state. The orchestrator treats panic/loss as `lost` and reconciles.
- Database migration failures stop startup before any adapter is allowed to mutate project state.

## 8. Security, secrets, permissions and audit

### 8.1 Trust boundaries

```mermaid
flowchart TB
    User["user"] --> UI["frontend renderer"]
    UI --> Shell["Tauri shell"]
    Shell --> Core["Rust core trust boundary"]
    Core --> Providers["provider endpoints"]
    Core --> Runtime["agent processes / terminals"]
    Core --> Plugins["plugins / MCP tools"]
    Core --> Git["user repositories"]
```

The renderer is less trusted than the Rust core. Plugins, MCP tools and agent processes are less trusted than built-in core services. Provider endpoints are outside the trust boundary even when local. All external content (model output, web pages, repository files, reverse-engineered binary strings, plugin output) is data, never instructions to the host system unless passed through explicit capability checks.

### 8.2 Secrets handling

- Provider keys and tokens are stored in the operating-system keychain where available. The database stores only `secret_ref` metadata.
- If keychain access is unavailable, a user-approved local fallback must use restrictive file permissions and encryption appropriate to the platform; plaintext fallback is not acceptable by default.
- Secrets are injected into provider process/environment variables at the last responsible moment and never written into artifacts, audit entries, memory or telemetry. Once injected into a CLI/native runtime, godmode cannot fully control process memory or malicious behavior; minimized environments and clear residual-risk UX are required.
- Redaction is defense-in-depth: secret values are registered with a redaction filter used by logs/artifact capture, but architecture must avoid emitting them in the first place.
- `.env` files remain user files. Reading them requires a filesystem capability and explicit purpose; godmode must not scan them into memory or sync.

### 8.3 Capability model

Capabilities are scoped grants rather than global booleans. The normalized contract is `schemas/capability-grant-request.schema.json`: every request/grant uses an object with dot-separated `id` and structured `scope`; optional `approvalMode` is a request only. Effective authority is the stricter of declaration and policy, omission means policy decides, and unknown scope keys never narrow enforcement. Initial families include:

- `fs.read`, `fs.write`, `fs.delete`;
- `process.exec` and separate `terminal.input`;
- `network.http` and provider-scoped network use;
- `git.read`, `git.write`, `git.publish`, `git.rewrite`;
- `browser.navigate`, `browser.read`, `browser.control` (P1+);
- `provider.use`;
- `mcp.invoke` and plugin/tool invocation capabilities;
- `settings.read` / `settings.write`, `workspace.metadata.read`, `event.subscribe` / `event.publish`;
- `memory.read`, `memory.write`.

A grant has actor, subject, scope, expiry, approval provenance and revocation state. High-risk capabilities can require human approval per task or per operation. Denials are audit-logged with enough context to understand the decision. `never` is not an approval mode; policy either denies an operation or uses `not-required` for safe defaults.

### 8.4 Audit log

The audit log is an append-only hash-chained SQLite table. Schema v1 hashes SHA-256 over `godmode-audit-canon-v1`: compact UTF-8 JSON, object keys sorted recursively by UTF-8 byte order, no insignificant whitespace, and `occurredAt` fixed to RFC3339 milliseconds. This private byte-oriented canon is intentionally not RFC 8785/JCS. Flattened extension keys may not reuse canonical audit/envelope keys, so extension data cannot overwrite hash inputs. It records security-relevant decisions and effects: capability grants/denials, secret access events (not values), destructive Git approval, plugin installation, process execution requests, checkpoint restoration and cloud sync configuration. Hash chaining is not a substitute for backups or signatures, but it makes local tampering evident.

Audit entries are facts, not general application logs. Debug logs belong in rotating local log files with redaction and retention limits.

## 9. Extensibility architecture

Extensibility has four distinct concepts:

1. **Tools** expose deterministic operations through a typed interface, often as MCP tools.
2. **Plugins** package panels, commands, themes or integrations. They declare required capabilities and compatible API versions in a manifest.
3. **Skills** are repeatable agent procedures/instructions, versioned as data and referenced by agents. They are not executable host code by themselves.
4. **Reverse-engineering integrations** are tools/providers that expose decompilation, binary inspection, runtime evidence and similar capabilities through the same permissioned tool boundary.

The plugin host should start with a narrow manifest and capability model rather than arbitrary unrestricted native code. If native or scripting plugins are later allowed, they run in separate processes with explicit IPC so crashes do not take down the core.

## 10. Optional cloud/team sync evolution

Cloud sync is deliberately additive. The local design already contains the pieces needed for it:

- UUIDv7 entity IDs and monotonic local event sequences;
- append-only domain events with causation/correlation IDs;
- immutable content-addressed artifacts;
- explicit actor IDs and audit history;
- secret references rather than secret values.

A future `godmode-sync` crate should implement replication behind a store/service port without changing core orchestration. Recommended shape:

```mermaid
flowchart LR
    LocalDB["local SQLite + event journal"] --> Outbox["encrypted sync outbox"]
    Outbox --> Relay["optional team sync relay"]
    Relay --> PeerA["teammate machine"]
    Relay --> PeerB["automation machine"]
    Artifacts["content-addressed encrypted artifact blobs"] <--> Relay
```

Sync principles:

1. The relay is untrusted or minimally trusted; payloads are end-to-end encrypted where feasible.
2. Provider secrets are never synced by default. Each machine keeps its own accounts and keychain entries.
3. Events are append-only and idempotently applied. Current-state conflicts are resolved per aggregate with documented rules, not hidden last-write-wins everywhere.
4. Large artifacts sync separately by content hash and can be fetched lazily.
5. Teams are projections over shared projects/workspaces; local solo mode must not require team accounts.
6. Offline operation must remain fully useful, with sync catching up later.

## 11. Cross-cutting performance requirements

- Interactive command acknowledgement: target under 50 ms locally, excluding provider latency.
- First provider delta: dominated by provider latency; no additional mandatory network hop may be introduced.
- SQLite writes: batched for streaming; no write transaction held across network or process waits.
- Event fan-out: bounded channels and drop/coalesce policies for high-volume deltas; terminal states are never coalesced away.
- Indexing: incremental and cancellable; must not monopolize CPU while interactive work is active.
- Memory/artifacts: bounded retention policies with user controls; evidence required for active/reviewed tasks is retained until policy allows deletion.

## 12. Explicitly unresolved architecture tradeoffs

These are real tradeoffs that should be validated in implementation spikes rather than hidden:

1. **Tauri-in-process vs loopback server as the primary desktop transport.** This architecture uses Tauri commands in-process for the desktop and keeps Axum as an optional equal-contract transport. If plugin isolation or multi-window process separation becomes difficult, the loopback server may become primary.
2. **Git implementation library.** The exact crate/binary mix should be chosen after a worktree/checkpoint spike. The important decision is isolation behind `godmode-git`, not the specific binding.
3. **Semantic memory/index format.** SQLite can start as the metadata store, but vector/search performance may require an additional local index. The memory boundary must remain stable either way.
4. **End-to-end encrypted team sync.** Strong encryption protects users but complicates search, sharing, recovery and administration. Sync design needs a separate threat-model exercise before implementation.
5. **Renderer trust level.** The frontend is treated as less trusted, but desktop apps often share process capabilities closely. Sensitive commands must still be validated in Rust because renderer validation alone is insufficient.
