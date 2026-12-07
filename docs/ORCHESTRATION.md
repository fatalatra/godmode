# godmode orchestration model

This document defines how godmode decomposes, executes, reviews, cancels and recovers agentic work. It complements `docs/ARCHITECTURE.md`: the architecture document defines crate boundaries and data ownership; this document defines the operational model.

## 1. Core concepts

| Concept | Meaning |
|---|---|
| **Coordinator** | A deterministic Rust scheduler/orchestrator. It enforces leases, DAG rules, capability checks and recovery. It is not an LLM and does not improvise state transitions. |
| **Task** | One owned line of work with instructions, state, budget, isolation mode, evidence and delivery status. |
| **Task DAG** | Directed acyclic graph of task dependencies within a project/workflow. Hierarchy (`parent_task_id`) is separate from dependency edges. |
| **Agent** | A versioned role definition: instructions, model policy, capabilities and behavior contract. |
| **Worker** | One execution instance of an agent assigned to a task. It may be a direct model-driven loop, a CLI agent process, or a supervised hybrid. |
| **Subagent/child worker** | A worker created for a child task with narrower scope and budget. It is visible, stoppable and accountable to the parent task. |
| **Turn** | One model interaction/response cycle attributable to a thread, task or worker. |
| **Review gate** | A required independent check before completion: automated verification, code review, security review or human approval. |
| **Escalation** | A durable request for input, permission, conflict resolution or judgment that blocks a task until answered or cancelled. |
| **Evidence manifest** | Immutable result record linking the diff, commands, checks, artifacts, cost, risks and open questions for a task. |

The main invariant: **the deterministic coordinator owns scheduling truth; AI agents propose actions inside constraints.** A model can recommend decomposition or review a diff, but it cannot self-assign a worktree, bypass a capability, or mark its own task complete.

## 2. Object model and ownership

```mermaid
flowchart TD
    Project["Project"] --> Thread["Thread / user conversation"]
    Thread --> RootTask["Root task"]
    RootTask --> ChildA["Child task: implementation"]
    RootTask --> ChildB["Child task: research"]
    ChildA --> WorkerA["Implementer worker"]
    ChildA --> GatesA["Review gates"]
    ChildB --> WorkerB["Research worker"]
    WorkerA --> Turns["Turns"]
    WorkerA --> Artifacts["Artifacts/evidence"]
    ChildA --> Worktree["Dedicated mutable worktree"]
```

Ownership rules:

1. A task belongs to exactly one project and optionally to an originating thread.
2. A task may have one active worker at a time. Retries create a new worker lineage and increment `attempt`.
3. A mutable task owns at most one worktree, and that worktree cannot be owned by another mutable task.
4. Parent tasks coordinate child outcomes but do not implicitly gain permission to mutate child worktrees.
5. Artifacts are immutable once recorded. Corrections create new artifacts.
6. Cost and latency roll up from usage events to turns, workers, tasks, parents and projects.

## 3. Task DAG model

### 3.1 Edge types

`task_edges.kind` uses three durable meanings:

- `blocks`: predecessor must reach `completed` before successor can become runnable.
- `informs`: predecessor output should be included as context if available, but it does not hard-block scheduling.
- `reviews`: successor is a review/gate task whose subject is the predecessor.

Hierarchy is represented by `parent_task_id`, not by a DAG edge. This separation matters: a parent can be blocked on children through `blocks` edges while still being the organizational parent.

### 3.2 DAG invariants

- The graph must remain acyclic for `blocks` and `reviews` edges. Cycle validation happens in the same transaction as edge insertion.
- Deleting or completing a task does not delete historical evidence; edges remain auditable.
- A task with unsatisfied `blocks` predecessors stays `queued`; it does not enter `blocked` merely because dependencies are incomplete.
- `informs` edges may point to failed/cancelled tasks, but the consumer must receive the outcome status and evidence.
- Fan-out and depth are bounded by project/user policy. Defaults should prevent accidental exponential agent swarms.
- Every child task has an explicit budget and cancellation scope inherited from its parent unless narrowed.

### 3.3 DAG state example

```mermaid
flowchart LR
    A["T1 research API constraints\ncompleted"] -->|blocks| C["T3 implement streaming client\nrunning"]
    B["T2 design schema\ncompleted"] -->|blocks| C
    C -->|reviews| D["T4 independent code review\nqueued"]
    C -->|informs| E["T5 update docs\nqueued"]
    D -->|blocks| F["T6 deliver/merge proposal\nqueued"]
    E -->|blocks| F
```

The scheduler should display dependency reasons to the user. “Waiting” is not enough; the UI must show *which* tasks block a task and what evidence they produced.

## 4. Scheduler design

### 4.1 Scheduling loop

The orchestrator is event-driven but conceptually implements this loop:

```text
on startup:
  run storage migrations
  reconcile expired leases, lost workers, interrupted operations and dirty worktrees

on relevant event or timer:
  cancel/reconcile expired worker leases
  compute runnable tasks:
    status = queued
    all blocking predecessors completed
    cancellation not requested
    capability/budget prerequisites satisfied
  rank runnable tasks by:
    user priority, interactive recency, deadline, dependency criticality, cost budget
  admit tasks while capacity allows:
    global worker limit
    per-provider/model concurrency limit
    per-project mutation/worktree constraints
    memory/CPU/process policy
  atomically for each admitted task:
    check current version/status
    create worker row and lease
    bind worktree if mutable
    transition task to running
    emit WorkerCreated/TaskRunning events in one transaction
  dispatch worker through runtime port
```

The atomic admission step is essential. Worker creation, task transition, lease acquisition and event emission must not be separate non-transactional operations.

### 4.2 Lease and heartbeat model

- Each running worker has `lease_expires_at` and `heartbeat_at`.
- The lease owner is a worker ID plus generation, not just a task ID.
- Heartbeats are lightweight and include runtime liveness plus progress metadata.
- Expired lease does **not** immediately mean failed. The reconciler first checks process liveness/output and then marks the worker `lost` if ownership cannot be proven.
- A new worker may only be started after the old worker is terminal or quarantined, preventing two concurrent writers for one task/worktree.

### 4.3 Capacity and fairness

The scheduler should reserve capacity for interactive user turns even when background workers are active. Priority is not purely FIFO:

1. user-facing cancellation and input replies first;
2. review gates for nearly complete work;
3. active high-priority implementation tasks;
4. background research/index maintenance last.

Provider rate limits and budget reservations are part of admission. Starting workers and then immediately rate-limiting them is wasteful and makes the UI feel unreliable.

## 5. Worker lifecycle

```mermaid
stateDiagram-v2
    [*] --> created
    created --> starting
    starting --> running
    running --> waiting_input: escalation/question
    waiting_input --> running: answer/grant
    running --> completing: result reported
    completing --> completed: manifest persisted
    created --> stopping: cancellation
    starting --> stopping: cancellation
    running --> stopping: cancellation
    waiting_input --> stopping: cancellation
    completing --> stopping: cancellation before final commit
    stopping --> cancelled
    starting --> lost: lease/heartbeat lost
    running --> lost
    waiting_input --> lost
    completing --> lost
    lost --> failed
    stopping --> failed: cleanup failure
```

Lifecycle rules:

- `created` is durable before any process starts, so crash recovery can see intent.
- `starting` covers runtime/session/worktree preparation.
- `running` means the worker can perform permitted work.
- `waiting_input` means a durable escalation is open; the worker may remain alive but must not continue the blocked line of work.
- `completing` means the worker has produced a claimed result but the manifest/state transition is not yet committed.
- `completed` means the worker finished cleanly; worker completion never directly completes the owning task. The task moves to `review_pending`, and if the required gate set is empty or already satisfied the coordinator can make a deterministic follow-up transition to `completed`.
- `lost` is transitional recovery evidence, not a hidden success/failure guess.
- `cancelled`, `failed` and `completed` are terminal.

## 6. Isolation and concurrent task safety

### 6.1 Worktree isolation

Default mutable execution uses one dedicated Git worktree per task:

```text
project repo:      /path/to/project
task worktree:     /path/to/project.godmode/worktrees/task_<id>
task branch:       godmode/task-<id>
base revision:     recorded at admission time
```

Rules:

- `worktrees.owner_task_id` is unique and transactionally bound to task admission.
- Before first mutation, create a checkpoint at the base/current state.
- Workers cannot write outside their allowed root without explicit capability approval.
- Shared read-only research may use a snapshot, but mutable tasks never share the same working tree.
- Parallel tasks that need the same files are allowed, but overlapping diffs increase merge risk. The scheduler should detect path overlap when possible and either serialize, warn, or require integration review.
- Cleanup requires explicit retention policy. Evidence artifacts must be copied or content-addressed before a worktree is removed.

### 6.2 Concurrency controls

Safety comes from layered controls, not from hoping agents behave:

1. SQLite single-writer transactions serialize durable state transitions.
2. Optimistic `version` checks prevent stale orchestrator instances from overwriting task state.
3. Unique active worker lease prevents duplicate executors.
4. Unique mutable worktree owner prevents filesystem collisions.
5. Operation journal records effectful commands before/after dispatch.
6. Capability checks restrict paths, network, process and Git operations.
7. Checkpoints protect destructive actions.
8. Review gates prevent unchecked merging/delivery.

### 6.3 Merge/delivery safety

godmode's MVP is a control plane, not an auto-merge bot. A completed task produces a reviewable delivery proposal. Applying that proposal to a shared integration branch is a separate privileged operation with its own task/checkpoint/audit record. Force-push, branch deletion and destructive reset require explicit human approval by default.

## 7. Delegation and subagents

This is the internal AI-team operating model the product uses for non-trivial objectives. Simple user turns can remain single-worker interactions, but any multi-step implementation should use explicit role separation when the cost of coordination is lower than the cost of unreviewed or context-exhausted work.

### 7.1 Role topology

```mermaid
flowchart TD
    Human["Human owner"]
    Coord["Deterministic Rust coordinator"]
    Planner["Planner agent"]
    Research["Research agent(s)"]
    Impl["Implementer agent(s)"]
    Review["Reviewer agent"]
    Security["Security reviewer"]

    Human --> Coord
    Coord --> Planner
    Planner --> Coord: proposed DAG
    Coord --> Research
    Coord --> Impl
    Impl --> Coord: result + evidence
    Coord --> Review
    Coord --> Security: risk-triggered
    Review --> Coord: pass/fail + evidence
    Security --> Coord: pass/fail + evidence
    Coord --> Human: decisions, escalations, final review
```

### 7.2 Role responsibilities

| Role | Responsibilities | Default isolation/context |
|---|---|---|
| Planner | Understand objective, inspect relevant context, propose task DAG, identify dependencies/risks, estimate budget. Does not implement. | Read-only project context; fresh planning context per major objective |
| Implementer | Execute one concrete task in one worktree, run narrow checks, produce diff/evidence. Must report uncertainty rather than hide it. | Dedicated mutable worktree; task-scoped write capability |
| Reviewer | Independently inspect diff, evidence and requirements; identify correctness/design regressions. Does not modify implementation by default. | Fresh context; read-only diff/artifacts; no access to implementer’s private reasoning except handoff summary |
| Security reviewer | Review sensitive changes, permissions, secrets handling, injection exposure, dependency changes and dangerous operations. | Fresh context; read-only plus security tooling; triggered by risk rules |
| Researcher | Answer bounded questions, compare approaches, inspect external/internal sources, return sourced concise findings. | Read-only or network-scoped; no repository mutation |
| Assistant agent (optional LLM) | Helps user understand state, summarize choices, draft escalations. It advises but does not replace deterministic scheduling. | Read-only orchestration projection |

The product may ship custom roles, but these roles are the default internal AI team because they separate generation from evaluation.

### 7.3 When to delegate

Delegate when at least one condition is true:

- subtasks have independent file ownership or separate verification paths;
- research can proceed in parallel with implementation;
- a fresh-context reviewer/security pass is required;
- the parent context is near exhaustion and a child can continue with a compact handoff;
- the work can be validated independently, making parallelism reviewable rather than chaotic.

Do **not** delegate when:

- the edit is tiny and decomposition overhead exceeds execution cost;
- two workers would mutate the same tightly coupled files without a clear merge plan;
- the task is primarily a single irreversible/external operation;
- budget or user instructions prohibit fan-out;
- the planner cannot define an acceptance criterion for the child task.

### 7.4 Delegation contract

A child task specification must include:

```yaml
schema_version: 1
task_id: "uuid"
parent_task_id: "uuid|null"
role: "implementer|researcher|reviewer|security|planner|custom"
objective: "single concrete outcome"
non_goals: ["explicitly out of scope"]
context_refs:
  memory_ids: []
  artifact_ids: []
  file_paths: []
acceptance_criteria:
  - "observable check or deliverable"
capabilities:
  - id: fs.write
    scope:
      paths:
        - ${worktree}/**
    approvalMode: workspace
  - id: process.exec
    scope:
      commands:
        - profile:test
    approvalMode: workspace
budget:
  max_cost_micro_usd: 0
  max_turns: 0
  max_wall_clock_ms: 0
isolation:
  mode: "worktree"
  base_revision: "sha"
evidence_required:
  - diff
  - commands
  - checks
review_policy:
  code_review: true
  security_review: "auto"
  human_approval: "if_high_risk"
```

The planner may propose the contract, but the coordinator validates it. Missing objective, acceptance criteria, capability scope or budget should be rejected before a worker starts.

## 8. Context compaction and handoff

Long-running agents must not fail silently when context windows fill. Context management is part of orchestration.

### 8.1 Compaction triggers

Compaction is triggered when any of the following occurs:

- estimated context use crosses a configurable soft threshold (default around 65-75% of the model window);
- projected next turn would cross a hard threshold (default around 85%);
- a worker is about to delegate or finish a major phase;
- a crash-recovery handoff is needed;
- the user asks for a smaller/cheaper context.

Token estimation may be imperfect, so triggers should include margin. The system must not wait until a provider rejects the request.

### 8.2 Handoff packet

A handoff is an artifact plus memory entries, not a raw dump of the whole transcript. Recommended schema:

```yaml
schema_version: 1
kind: agent_handoff
created_at: "timestamp"
project_id: "uuid"
task_id: "uuid"
from_worker_id: "uuid"
objective: "what the worker is trying to accomplish"
current_state:
  task_status: running
  worktree_path: "path"
  base_revision: "sha"
  current_diff_artifact_id: "uuid"
constraints:
  user_requirements: []
  architectural_rules: []
  non_goals: []
decisions_made:
  - decision: "..."
    reason: "..."
    evidence_artifact_ids: []
work_done:
  - summary: "..."
    files: []
    commands: []
failed_attempts:
  - symptom: "..."
    command_or_turn: "..."
    artifact_ids: []
open_questions:
  - "..."
next_steps:
  - "..."
risks:
  - "..."
secrets_redacted: true
token_budget_hint: "compact|normal|detailed"
```

Quality rules:

- Include causality and decisions, not just a checklist of actions.
- Link evidence artifacts instead of pasting large logs.
- Explicitly state failed approaches so the next worker does not repeat them.
- State uncertain facts as uncertain.
- Redact secrets before writing the artifact.
- The receiving worker must acknowledge the objective and constraints in its first turn; mismatch triggers an escalation rather than silent drift.

### 8.3 Handoff flow

```mermaid
sequenceDiagram
    participant W1 as Worker A
    participant Mem as godmode-memory
    participant Store as godmode-store
    participant Coord as coordinator
    participant W2 as Worker B

    W1->>Mem: request compaction / phase summary
    Mem->>Store: write handoff artifact + memory links
    Coord->>Store: record WorkerHandoff event
    Coord->>W2: start with handoff artifact + scoped context
    W2->>Coord: acknowledge objective/constraints
    alt acknowledgement matches
        Coord->>W2: continue task
    else mismatch or missing critical context
        Coord->>W1: pause/terminate lineage
        Coord->>Store: open escalation
    end
```

## 9. Review gates and evidence

### 9.1 Gate types

| Gate | Purpose | Typical trigger |
|---|---|---|
| Automated verification | Run configured checks/tests/build/lint and preserve output. | Every mutable implementation task |
| Code review | Independent correctness/design review of diff and acceptance criteria. | Every mutable implementation task unless explicitly waived by policy |
| Security review | Secrets, permissions, injection, unsafe process/network/Git behavior, dependency risk. | Sensitive paths/capabilities/dependencies or high-risk operations |
| Human approval | Final judgment for destructive, expensive, ambiguous or user-visible delivery actions. | High-risk policy or user setting |

Gate statuses: `pending`, `running`, `passed`, `failed`, `waived`, `cancelled`. Waivers require actor, reason and audit entry.

A gate is a durable review object attached to the subject task. An automated gate can run inside the coordinator/runtime without becoming a separate DAG node. When a fresh-context reviewer or security agent is required, the coordinator represents that review as a review task/worker linked to the subject by a `reviews` edge; the gate row still records the decision on the subject task. This avoids duplicating review truth in two places.

Review tasks do not recursively require the same implementation review gates by default; otherwise every review would spawn another review. They still require evidence, capability limits and optional human escalation. If a project explicitly wants meta-review, depth policy must cap it.

### 9.2 Evidence manifest schema

The manifest is the unit passed to reviewers and attached to task completion:

```yaml
schema_version: 1
kind: result_manifest
task_id: "uuid"
worker_id: "uuid"
attempt: 1
outcome: "success|partial|failed|cancelled"
objective: "..."
base_revision: "sha"
final_revision_or_patch: "sha-or-artifact"
diff_artifact_id: "uuid"
changed_files:
  - path: "..."
    change: "added|modified|deleted|renamed"
commands:
  - command: "..."
    cwd: "..."
    exit_code: 0
    log_artifact_id: "uuid"
checks:
  - name: "..."
    status: "passed|failed|skipped"
    artifact_id: "uuid"
browser_or_runtime_evidence: []
usage:
  cost_micro_usd: 0
  cost_status: "reported|estimated|unknown|subscription|quota"
  input_tokens: 0
  output_tokens: 0
  latency_ms: 0
risks: []
open_questions: []
security_relevant_changes: []
missing_evidence: []
```

Rules:

- Missing evidence must be explicit in `missing_evidence`; absence is not interpreted as success.
- Reviewers evaluate requirements against artifacts, not worker self-confidence.
- A failing command does not automatically fail the task if the user’s objective allowed it, but the failure must be visible and explained.
- Result manifests are immutable. Follow-up review comments create separate artifacts/events.

### 9.3 Review flow

```mermaid
sequenceDiagram
    participant Impl as implementer worker
    participant Coord as coordinator
    participant Store as store/journal
    participant Rev as reviewer worker
    participant Sec as security reviewer
    participant Human as user

    Impl->>Coord: report result
    Coord->>Store: persist manifest; task -> review_pending
    Coord->>Rev: start review with manifest + fresh context
    opt security triggers present
        Coord->>Sec: start security review
    end
    Rev->>Store: record ReviewGatePassed/Failed + artifact
    Sec->>Store: record SecurityGatePassed/Failed + artifact
    alt all required gates pass
        Coord->>Store: task -> completed
        Coord->>Human: present delivery proposal
    else any required gate fails
        Coord->>Store: task -> changes_requested
        Coord->>Impl: optional repair child/next attempt with feedback
    end
```

Review independence matters: the reviewer should not simply continue the implementer’s conversation context. It receives a compact task contract, manifest, diff and relevant evidence in a fresh context. This reduces rationalization and missed regressions.

## 10. Cancellation model

Cancellation is a first-class orchestration operation.

### 10.1 Cancellation scopes

- **Turn cancellation**: stop current model stream; worker/task may continue if appropriate.
- **Worker cancellation**: stop one worker and its process tree/streams.
- **Task cancellation**: cancel active worker plus cancellable child tasks and gates.
- **Project/workflow cancellation**: cancel all active tasks in a user-selected scope.

### 10.2 Cancellation flow

```mermaid
flowchart TD
    Req["Cancel command recorded"] --> State["mark cancellation requested in same tx"]
    State --> Children["propagate to child tasks/workers"]
    Children --> Providers["cancel provider streams"]
    Children --> Runtime["stop process groups cooperatively"]
    Runtime --> Grace["bounded grace period"]
    Grace --> Force["force kill remaining process group"]
    Providers --> Evidence["preserve partial output/usage"]
    Force --> Evidence
    Evidence --> Terminal["commit terminal cancelled state once"]
```

Rules:

- Cancellation is idempotent. Repeating it must not corrupt state or double-count usage.
- A worker is not required to finish writing a large artifact before stopping; already captured evidence is preserved.
- If cancellation races completion, the first successful durable transition wins and the race is recorded in the event payload.
- Worktree cleanup is separate from cancellation. The user may need the dirty tree as evidence.
- Cancellation of a parent cascades by default but can be configured to let independent children finish for inspection.

## 11. Crash recovery

### 11.1 Recovery inputs

On startup the orchestrator reconciles:

- non-terminal workers with expired leases/heartbeats;
- runtime process/session liveness;
- tasks in active states without valid workers;
- turns in `streaming` or `finalizing` without live provider streams;
- `operation_journal` rows stuck in `dispatched`;
- worktrees in `creating`/`removing`/`failed` states;
- checkpoints in `creating`/`restoring`;
- unprocessed domain events/outbox rows.

### 11.2 Recovery decision table

| Observed state | Recovery action |
|---|---|
| Worker lease expired but process alive and responsive | Refresh/transfer lease only if worker generation matches; otherwise quarantine and stop duplicate |
| Worker lease expired and process absent | Mark worker `lost`, preserve artifacts, evaluate safe retry |
| Turn streaming with no live connection | Mark turn `failed` or `cancelled` as evidence dictates; do not invent final output |
| Operation `planned` but not dispatched | Safe to discard or dispatch once, depending on transaction consistency |
| Operation `dispatched` with unknown process result | Do not retry automatically; inspect process/log state or escalate |
| Worktree creation half-complete | Quarantine path, create fresh worktree if needed, preserve diagnostic artifact |
| Checkpoint restore interrupted | Do not continue task; require explicit user recovery decision |
| Review gate running but reviewer lost | Start a new reviewer attempt using immutable manifest; review is read-only so retry is safe |

Crash recovery must distinguish **safe retry** from **unknown side effect**. Pure generation and read-only review are usually safe. File/process/Git mutations are not automatically safe once dispatched.

### 11.3 Recovery invariants

- There is never more than one active worker generation for a task.
- A lost worker cannot regain write access merely by resuming its process; the coordinator must reauthorize it.
- Partial evidence is preserved rather than deleted to hide failure.
- Recovery decisions emit audit/domain events so the user can understand what happened.
- Automatic retry counts are bounded and visible.

## 12. Escalation model

Escalations are durable messages, not chat-only interruptions. Types include:

- `input-needed`: ambiguity or missing requirement;
- `permission-needed`: capability approval required;
- `conflict-detected`: overlapping worktree/diff/merge risk;
- `budget-exceeded`: cost/time/token threshold reached;
- `review-failed`: required gate needs human judgment;
- `recovery-decision`: crash/unknown side effect requires user choice.

Escalation flow:

```mermaid
stateDiagram-v2
    [*] --> open
    open --> answered: user/coordinator reply
    open --> superseded: newer question replaces it
    open --> cancelled: owning task cancelled
    answered --> applied: worker/task state updated
    applied --> [*]
    superseded --> [*]
    cancelled --> [*]
```

Rules:

- Opening an escalation transitions the worker to `waiting_input` and the task to `blocked` if no other useful work can continue.
- Answers are recorded with actor and provenance.
- Escalations must include concise context, options and evidence links; they should not force the user to read raw logs.
- Model-generated questions do not bypass capability policy. Permission escalation is validated by the deterministic coordinator.

## 13. Example end-to-end flow

```mermaid
sequenceDiagram
    participant U as user
    participant API as godmode-api
    participant Coord as coordinator
    participant Plan as planner agent
    participant Store as SQLite journal
    participant Git as godmode-git
    participant Impl as implementer worker
    participant Prov as provider
    participant Rev as reviewer agent

    U->>API: create objective in thread
    API->>Store: commit thread/task + TaskCreated
    Coord->>Plan: analyze objective/read-only context
    Plan-->>Coord: proposed DAG + budgets + risks
    Coord->>Store: validate DAG; create child tasks/edges
    loop capacity available
        Coord->>Store: admit task; bind worker lease
        Coord->>Git: provision worktree + checkpoint
        Git-->>Store: WorktreeProvisioned + CheckpointActive
        Coord->>Impl: start implementer contract
        Impl->>Prov: streaming model turns
        Prov-->>Impl: deltas/tool calls
        Impl->>Git: mutate files/run checks inside worktree
        Impl->>Store: artifacts, usage events, logs
        Impl-->>Coord: result claimed
        Coord->>Store: persist result manifest; task -> review_pending
        Coord->>Rev: independent review with manifest/diff
        Rev-->>Store: review decision + evidence
        alt gates passed
            Coord->>Store: task -> completed
        else gates failed
            Coord->>Store: task -> changes_requested
        end
    end
    Coord-->>U: task graph, evidence, cost and delivery proposal
```

Important properties of this flow:

- The planner does not directly start workers.
- The implementer does not mark its own task complete.
- Review uses a fresh context and immutable evidence.
- Every provider attempt and mutation is attributable to task/worker/turn.
- The user sees cost, latency, evidence and blockers continuously rather than only at the end.

## 14. Concurrent task example

```text
T10 implement provider retry policy     worktree W10   files: providers/*
T11 add cost dashboard                  worktree W11   files: frontend/cost/*
T12 refactor shared types               worktree W12   files: types/*
```

- T10 and T11 can run concurrently: disjoint ownership and independent checks.
- T12 may affect both. The scheduler either makes T10/T11 `blocks` successors of T12, or warns/creates a conflict escalation if they started first.
- If T10 and T11 both modify shared contracts, path-overlap detection marks integration risk and requires reviewer attention even though their worktrees are separate.
- Cancellation of T10 does not affect T11 except that dependency consumers of T10 remain queued or are escalated.

## 15. Metrics and observability

The orchestration layer should expose local observability without requiring external telemetry:

- task queue depth, runnable count, running workers, blocked count;
- worker heartbeats/lease expiry events;
- provider TTFT, total latency, failure and cancellation rates;
- cost by task/thread/project/model/provider;
- review gate pass/fail latency and common failure reasons;
- crash recovery actions and unknown-side-effect escalations;
- artifact storage growth and cleanup outcomes.

Diagnostics are stored locally and redacted. Optional export can bundle sanitized evidence for support, but no automatic external telemetry is required for the product to function.

## 16. Orchestration anti-patterns

Do not build these patterns into godmode:

- LLM-owned mutable scheduler state;
- hidden background workers with no task or evidence;
- shared mutable checkout for parallel implementation tasks;
- automatic retry of unknown effectful operations after crash;
- review performed only by the same uninterrupted implementer context;
- cost displayed only after final completion;
- cancellation implemented as “stop rendering tokens” while provider/process continues;
- plugin/MCP tools receiving ambient filesystem, network and secret access;
- treating missing test evidence as a passing check;
- cloud coordination as a requirement for local task execution.

## 17. MVP orchestration slice

The first useful implementation should include only the smallest reliable subset:

1. task creation and status transitions;
2. single active worker per task;
3. dedicated worktree binding;
4. direct turn streaming/cancellation;
5. artifacts for logs/diffs/check output;
6. usage events;
7. manual retry/cancel;
8. simple review gate with independent reviewer context;
9. startup reconciliation for expired leases and interrupted workers.

DAG fan-out, planner roles, automatic compaction and rich escalation types should be designed for from day one but can roll in after the single-task lifecycle is trustworthy.
