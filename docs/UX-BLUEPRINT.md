# godmode UX Blueprint

Version: 0.2 — P0 implementation-ready direction
Audience: product, design, React/TypeScript implementation workers
Scope: UX architecture and behavior only; no frontend implementation in this document.
Contract authority: `docs/P0-SPEC-ADDENDUM.md` resolves older draft ambiguities.

## 1. Experience position

godmode is a **local-first control plane for agentic development**, not a chat application with code attachments. The product should feel like a precision operations console: dense, fast, reviewable, and calm under parallel load.

The user is a professional developer supervising one or more agent workers. They need to answer three questions in under one second:

1. What is running right now?
2. What needs my decision?
3. What evidence proves the work is good?

Everything else is secondary detail.

### Experience principles

1. **Control plane before conversation** — chat is one view of a task, not the product's center of gravity.
2. **One task, one line of truth** — each task owns its worktree, workers, provider usage, evidence, checks, and delivery state.
3. **Neutral until meaningful** — color is reserved for state, attention, and action. Decorative color is noise.
4. **Keyboard is the primary interface** — pointer interactions remain excellent, but no core action requires a mouse.
5. **Evidence is attached, not narrated** — tests, terminal output, screenshots, diffs, logs, and artifacts travel with the task.
6. **Cancellation is a first-class operation** — every running turn and worker can stop quickly and visibly.
7. **Local trust** — local storage, user-owned credentials, explicit provider access, and no hidden cloud dependency.
8. **Dense does not mean cramped** — compact rows, clear grouping, strong typography, and enough negative space to scan.

## 2. Original visual identity

Working design concept: **Field Console**.

The identity is inspired by aviation instruments, build systems, and operations rooms — not by consumer AI assistants. It should feel engineered rather than magical.

### Visual attributes

- **Carbon-graphite surfaces**: near-black layered panels in dark mode; no pure-black voids except terminal/sunken wells.
- **Signal-cyan accent**: used for the current task, active stream, primary action, focus, and healthy live work.
- **Measured status colors**: green means complete/healthy, amber means waiting/review/degraded, red means failed/destructive attention, blue means informational or transfer.
- **Instrument typography**: compact labels, tabular numerals, monospaced operational data, restrained capitalization.
- **Hairline structure**: separators and borders are thin and low-contrast; elevation is subtle.
- **Data as texture**: DAG edges, sparklines, latency bars, cost meters, logs, and diff hunks provide visual richness. No decorative illustration is needed.
- **Fast tactile rhythm**: small movements, quick fades, precise state changes, no theatrical transitions.

### Explicitly avoid

- purple or magenta “AI” gradients;
- glowing orb/chatbot motifs;
- emoji as interface icons;
- oversized equal-weight metric cards as the main screen;
- blank grey wireframes in the product;
- modal-heavy workflows;
- hidden destructive actions;
- fake metrics or unexplained progress spinners.

## 3. Domain model and terminology

Use these terms consistently in UI copy, state, and APIs.

| Term | Meaning | UX consequence |
|---|---|---|
| Project | A local repository or workspace opened in godmode | Owns default provider settings, budgets, tasks, and permissions |
| Task | One bounded line of work | Owns one worktree, thread, diff, checks, artifacts, and delivery state |
| Worker | An executing agent or subprocess assigned to a task | Visible, stoppable, restartable, and attributable |
| Subagent / helper worker | Nested worker started by another worker | Shown in hierarchy with parent linkage and nesting limits |
| Turn | One prompt/response cycle within a thread | Cancellable, attributable to provider/model, costed |
| Provider session | Authenticated direct provider or local runtime connection | Displays health, latency, rate limits, and account/runtime identity |
| Run | One execution attempt for a task or check | Has logs, duration, exit state, and artifacts |
| Evidence | Verifiable output attached to work | Includes check results, screenshots, terminal excerpts, traces, files, and diffs |
| Review gate | A point where a human decision is required | Appears in attention queue and task detail |
| Artifact | Durable output produced by work | Stored locally and linked to task/run/worker |

Dependency wording: use “depends on,” “blocked by,” and “unblocks,” not abstract graph jargon.

## 4. Information architecture

### Object hierarchy

```text
godmode
└── Project
    ├── Tasks
    │   ├── Thread
    │   │   └── Turns / tool calls / messages
    │   ├── Workers
    │   │   └── Subagents
    │   ├── Worktree
    │   │   ├── Files
    │   │   ├── Editor buffers
    │   │   ├── Diffs
    │   │   └── Merge state
    │   ├── Terminal sessions
    │   ├── Browser previews
    │   ├── Checks
    │   ├── Artifacts / evidence
    │   ├── Provider usage
    │   └── Review / delivery state
    ├── Project settings
    ├── Provider accounts and model preferences
    ├── Plugins / skills / MCP servers
    └── Usage and budgets
```

### Product surfaces and P0 placement

P0 uses one primary main surface with tabs. “Surface” below describes product function; the placement column prevents the earlier ambiguity where Files was called primary but omitted from supported main surfaces.

| Surface | P0 placement | Purpose | Primary actions |
|---|---|---|---|
| Projects | Projects screen / navigator header | Select and inspect local workspaces | Open, add, configure |
| Task list | Navigator and Orchestration tab | Scan and control all work in a project | Create, filter, reorder, cancel, open |
| Thread | Main tab | Understand and steer one task | Send, stop, edit instruction, attach context |
| Provider session | Inspector section + Settings tab | Make provider access, auth, health and cost explicit | Switch, pin, cap, test, repair |
| Files | Navigator section, not a P0 main tab | Navigate the task worktree; selecting a file opens Editor | Open, reveal, search, add context |
| Editor | Main tab | Inspect and edit source | Save, annotate, jump to diff |
| Terminal | Bottom console tab | Run and inspect processes | Interrupt, restart, copy, attach evidence |
| Diffs | Main tab | Review exact changes | Approve, request changes, open file, resolve |
| Checks | Bottom console tab | Prove correctness | Run, rerun failed, open log, attach evidence |
| Artifacts | Inspector/evidence list in P0; richer surface P1 | Retain evidence and outputs | Open, copy path, pin, prune |
| Usage/cost | Main tab | Make spend and speed visible | Set caps, export, inspect model/account |
| Settings | Main tab | Configure product and project | Edit, test, enable/disable, reset |
| Browser | Disabled P1 placeholder only | Future verification-oriented preview | No fake P0 action |

### Navigation model

The app uses one project at a time as the navigation root. Inside a project, the task is the dominant object.

Recommended internal routes/state keys:

```text
/projects
/projects/:projectId/tasks
/projects/:projectId/tasks/:taskId/thread
/projects/:projectId/tasks/:taskId/editor?path=<workspace-relative-path>
/projects/:projectId/tasks/:taskId/diff
/projects/:projectId/tasks/:taskId/orchestration
/projects/:projectId/tasks/:taskId/usage
/projects/:projectId/settings
/settings
```

The UI can be implemented with client-side routing even though it is a desktop app. Deep links should restore project, task, surface, selected worker, and focused diff file where possible.

## 5. Application shell

### Default shell

```text
┌──────────────────────────────────────────────────────────────────────────────┐
│ Title / command strip: project · task · worktree · provider · budget · status │
├──────────────┬──────────────────────────────────────────────┬────────────────┤
│ Navigator    │ One primary surface with tabs                │ Inspector      │
│ projects     │ Thread / Editor / Diff / Orchestration /     │ orchestration  │
│ tasks        │ Usage / Settings                             │ provider       │
│ attention    │                                              │ evidence       │
├──────────────┴──────────────────────────────────────────────┴────────────────┤
│ Bottom console: terminal / checks / logs / problems                           │
└──────────────────────────────────────────────────────────────────────────────┘
```

The shell is persistent; content inside panes changes. This prevents navigation disorientation while tasks stream in parallel.

### Command/status strip

Always visible, 40px high in default density.

Left to right:

1. project name and branch/worktree;
2. active task title or “No active task”;
3. provider/model chip;
4. live cost for active task;
5. running worker count;
6. attention/review count;
7. network/provider status;
8. settings and command palette affordance.

The strip must remain readable at small widths. Priority order when truncated: attention count, cancellation-critical status, provider/model, task title, project.

### Main layout modes

These are layout presets, not separate products.

| Mode | Use | Main arrangement |
|---|---|---|
| Implement | Steer an active task | Thread or Editor as the single visible main tab, terminal bottom |
| Review | Decide whether work is acceptable | Diff main tab, checks/evidence/attention in inspector and bottom console |
| Orchestrate | Supervise parallel work | Orchestration main tab, workers in inspector, aggregate checks bottom |
| Operate | Debug runtime or provider behavior | Terminal/logs bottom-forward layout, provider session in inspector |

`Implement` is the default for a running task. `Review` becomes suggested when a review gate appears, but never force-switches while the user is typing. Splitting the main surface into simultaneous thread/editor or diff/editor panes is P1; P0 always shows one main tab at a time.

## 6. Orchestration UX

Orchestration is a first-class citizen, not a hidden log.

### Task lifecycle

```text
draft
  → queued
  → provisioning worktree/runtime
  → running
  → waiting:user | waiting:dependency | waiting:provider | waiting:approval
  → review
  → approved
  → merging
  → done

Any active state may transition to:
  cancelling → cancelled
  failed
  crashed
  escalated
  blocked
```

Use exact substates in data, but compress copy for scanning. Example: “Waiting” with a reason chip rather than five long labels.

### Required visual encoding

Every status uses **three redundant signals**:

1. text label;
2. icon/shape;
3. semantic color.

Never rely on color alone. Status dots are 8px by default and use distinct shapes where practical: hollow for queued, animated pulse for running, pause bar for waiting, diamond for review, triangle for escalation, square for terminal failure.

### Parallel task list

Default grouping:

1. Needs attention — escalations, approvals, conflicts, crashes, budget overruns;
2. Running — active work ordered by most recent meaningful progress;
3. Waiting — dependencies, provider limits, user input;
4. Review — completed work awaiting decision;
5. Done / cancelled — collapsible history.

Each task row shows:

- status and title;
- worker/runtime identity;
- current activity in one terse line;
- elapsed time and heartbeat age;
- cost so far;
- dependency or blocked-by chip;
- dirty file/check failure count when relevant;
- primary contextual action.

Rows are 32px in default density and 28px in compact density. Do not turn the list into large cards.

### Task detail orchestration view

The inspector contains an “Execution” section. In P0 a task normally has one worker; nested helpers below show the post-P0 shape and must collapse gracefully to the single-worker case:

```text
Task
├─ Worker A  running  04:12  $0.083  82 tok/s
│  ├─ helper: test-runner  waiting:dependency   (P1 nested worker)
│  └─ helper: check-runner  running             (P1 nested worker)
└─ Worker B  review-gate  evidence 5/6          (P1 parallel worker)
```

Worker rows expose: pause/stop, restart, inspect terminal/log, jump to output, and copy worker ID. Destructive process termination is explicit; ordinary cancellation does not require a modal.

### Dependencies

Dependency UX must answer “why can't this start?” immediately.

- A blocked task shows `Blocked by TASK-123` as a clickable chip.
- The dependency graph is compact and horizontal-first; use a graph only when dependencies are non-linear.
- Dependency edges show type: finish-to-start default, artifact handoff, review approval, or manual hold.
- Cyclic dependency detection produces an error state with exact cycle path.
- When a dependency completes, dependent rows update within 250ms.

### Waiting states

Waiting is never a spinner by itself. Show the reason, elapsed time, next automatic action, and user override.

Examples:

- `Waiting for TASK-102 to finish — 03:41 elapsed — start automatically when done`;
- `Rate limited by OpenRouter — retry in 42s — switch model`;
- `Waiting for approval to delete generated cache directory — approve or deny`.

### Review gates

Review gates are decision objects with evidence attached. A gate card contains:

1. exact action or merge being requested;
2. blast radius: files, commands, processes, credentials/capabilities, or branches affected;
3. evidence checklist status;
4. diff/check summary;
5. approve, request changes, deny/cancel actions;
6. consequence text for destructive or irreversible operations.

Approval cards should be inline in the thread/inspector, not blocking modals, unless the action is truly destructive. For destructive operations, use a focused confirmation sheet and require the exact action to be visible.

### Escalations

An escalation means the agent cannot safely or usefully continue without a human or higher-level coordinator decision.

Escalation cards include:

- question or blocker;
- what was tried;
- relevant logs/files;
- recommended next action if one exists;
- reply field;
- reassign/restart/cancel controls.

Escalations go to the attention queue and badge the task. The attention queue is global within a project and sorted by urgency, not arrival time alone.

### Progress evidence

Running work must expose evidence as it appears:

- check started/passed/failed events;
- terminal command completion;
- browser screenshot capture (P1);
- files changed;
- patch/diff updates;
- artifact creation;
- provider retries and rate-limit events.

Show “last meaningful progress” separately from heartbeat. A process can be alive but unproductive; UI copy should not imply otherwise.

### Cancellation

Cancellation behavior:

- `Cancel` is visible on every active turn, worker, and task.
- Pressing cancel immediately enters `cancelling` and disables duplicate presses.
- The UI shows what is being stopped: stream, subprocess, worker tree, or queued start.
- If cancellation exceeds a configurable timeout, surface `Still stopping` with process details and a force-stop action.
- Partial results are preserved and labelled `partial`.
- Cancellation is never silently interpreted as failure.

## 7. Provider and model UX

Provider speed and transparency are central product differentiators.

### Provider/model chip

The persistent chip displays:

```text
OpenRouter · anthropic/claude-sonnet · 184ms TTFB · $0.083
```

At narrow widths it collapses to provider icon/text, model short name, and cost. Health is a dot plus text in tooltip/inspector.

Clicking opens the model switcher; right-click or secondary action opens provider details.

### Quick switching

The model switcher is a command-palette surface (`Mod+Shift+M`) optimized for keyboard selection.

Sections:

1. Current;
2. Pinned;
3. Recent;
4. Recommended for this task type;
5. All available providers/models.

Rows show provider, model, capability tags, context size, observed latency, observed cost, status, and whether switching affects the next turn or current worker. The current row is pinned to the top while open.

### Pinning

Users can pin up to five models to numeric shortcuts. Pins belong to the user, not the project. Project defaults can suggest pins but not silently override them.

Pin UX:

- filled pin means user-pinned;
- outlined pin means project-recommended;
- a pinned model that becomes unavailable stays visible with `unavailable` state instead of disappearing.

### Scopes

Provider/model selection has explicit scope precedence:

```text
turn override > worker override > task default > project default > user default
```

The UI must label which scope a setting came from. Changing a task default must not retroactively rewrite cost attribution for previous turns.

### Metrics

For each active stream expose:

- time to first byte/token;
- tokens per second;
- input/output/cache token counts when available;
- cost so far;
- retry count;
- provider queue/rate-limit state;
- elapsed time.

Use tabular numerals. Update at 2–4Hz maximum to avoid visual noise; instant values may be smoothed while preserving raw values in detail views.

### Budget caps

Budgets exist at user, project, and task scopes.

States:

- normal: below 70%;
- warning: 70–89%;
- critical: 90–99%;
- exceeded: hard cap reached or estimated next turn exceeds cap.

At warning/critical, show a small meter in the task row and provider chip. A hard cap is enforced by preflight rejection or real mid-stream cancellation; it is never implemented as a visual pause while the provider/runtime continues. After hard-cap cancellation the user may raise the cap, switch model/account, approve continuation as a clearly linked new turn, or cancel the task.

A soft cap warns but does not interrupt. The cap type, cost state (`reported`, `estimated`, `unknown`, `subscription`, `quota`) and remaining budget must be explicit.

### Model comparison

Model comparison is P1, not P0. In P0 the Usage surface may show observed per-provider/per-model latency, cost state, cancellation/failure rate and task attribution as factual history, but it must not present a comparison workflow or quality ranking.

In P1, comparison is metric-first rather than a scientific benchmark: compare recent runs of similar tasks, show latency/cost/completion/check pass/edit volume/cancellation rates, preserve raw run links and avoid claiming quality without evidence. A side-by-side replay comparison is P2 and must be clearly marked as a comparison run with separate cost attribution.

### Direct provider status

Provider status surfaces:

- authenticated / missing credentials / expired credentials;
- reachable / unreachable;
- degraded latency;
- rate limited with retry time;
- local runtime online/offline (for Ollama or CLI runtimes);
- account/org identity without exposing secrets.

Never print API keys in UI, logs, errors, or copyable diagnostic bundles.

### Handoff between models

Model handoff is explicit and auditable. The handoff package contains:

1. task objective;
2. decisions already made;
3. files touched and current diff summary;
4. checks run and outcomes;
5. open questions;
6. next action;
7. important constraints;
8. relevant artifacts.

The user chooses whether the new model resumes, restarts the current turn, or only advises. Never silently swap provider/model mid-turn. If a provider fails, automatic fallback is allowed only when the user has configured it, and the fallback event is visible in the timeline.

## 8. Surface behavior details

### Active thread

The thread is an operational transcript, not a stack of chat bubbles.

Composition:

- composer docked at bottom of thread pane;
- user turns compact but distinct;
- agent turns stream as structured blocks;
- tool calls collapse to one-line rows with status, duration, and target;
- file references are clickable chips;
- evidence cards attach inline and in the inspector;
- long output is virtualized and collapsible.

Streaming shows a thin caret/progress rule and the live provider metrics. The first byte should feel immediate; if waiting more than 500ms, show the exact cause (`connecting`, `queued`, `rate limited`, `starting runtime`).

#### Composer anatomy

The P0 composer contains:

- multiline input with drafts preserved per task/thread;
- provider/model chip for the next turn and the scope that supplied it;
- context attachment chips with type/path/token estimate where available;
- preflight cost/budget hint when available;
- send button plus visible shortcut hint;
- cancel button while streaming;
- state row for connecting, queued, rate-limited, auth, provider or budget failures.

`Enter` sends in single-line mode and `Shift+Enter` inserts a newline. Expanded multiline mode uses `Mod+Enter` to send. Switching panes, receiving stream events or provider errors must not lose the draft. Attachments are references with provenance, not silent file-content dumps.

#### Transcript stickiness, growth and recovery rendering

- Stick-to-bottom is active only while the user is within approximately 48px of the bottom and has not deliberately scrolled away.
- Upward scroll, text selection or keyboard navigation releases stickiness; a `New output` pill appears while streaming.
- `End`, clicking the pill or sending a new message re-engages stickiness.
- Streaming appends blocks incrementally without full-transcript reflow. Tool rows update in place; metrics update at 2–4Hz.
- Reconnect/resume rendering uses explicit boundary cards: `stream interrupted`, `reconnected`, `resumed`, `partial output preserved` or `final state unknown`. Missing deltas are never invented.
- P0 caps are 64KiB inline text, 256KiB per evidence preview and 10,000 transcript rows before aggressive collapsing. Overflow links to evidence references.
- Cancelled/crashed partial output remains labelled `partial`.


### Files

Files is a navigator/tree surface in P0, not a primary main tab. Selecting a file opens or focuses the Editor main tab. The file tree is task-worktree aware. It shows:

- modified/added/deleted/conflicted markers;
- files referenced by the active turn;
- files touched by checks;
- ignored/generated files dimmed but still discoverable;
- symlink/external-path warnings.

Multi-select is possible, but destructive file operations require explicit confirmation. “Add to context” must show token/size estimate where practical.

### Editor

The editor is a review-and-patch surface in MVP, not a full IDE replacement.

Required behavior:

- Monaco or equivalent editor with syntax tokens mapped from `design/tokens.json`;
- dirty buffer state visible in tab and file tree;
- conflict markers use the conflict state treatment;
- diff decorations connect editor lines to diff hunks;
- save does not silently stage or commit;
- agent-edited lines can be attributed by turn/worker when data is available.

### Terminal

Terminal sessions belong to tasks/workers but can be opened at project scope.

- Each tab shows process state, elapsed time, and exit code.
- `Ctrl+C` inside terminal remains process interrupt and is not hijacked for copying.
- Copy uses `Mod+C` only when selection exists; otherwise it passes through according to platform convention.
- Long-running commands show a compact header even when scrolled.
- Output can be pinned as evidence with a permalink.

### Browser

Browser verification is P1. In P0 the Browser surface may exist only as a disabled placeholder explaining that browser evidence/control is not part of the vertical slice. It must not show fake navigation, screenshots or controls.

When implemented in P1, the preview is verification-oriented: URL, viewport, reload state, page title, console/network badges and screenshot evidence with URL, viewport, timestamp and task ID.

### Diffs

Diffs are first-class review objects.

- File list groups by source: agent edits, user edits, generated, conflicted.
- Hunks are collapsed context-first with expansion controls.
- Comments/annotations are attached to lines and survive refresh where possible.
- Review state is per task, not per individual file only.
- Merge conflicts are a blocking state with a dedicated resolver path.

### Checks

Checks are evidence units.

Rows show command, status, duration, cache state, runner/worker, and failure summary. Failed checks expand to exact failing output. Rerun actions are explicit: rerun failed, rerun all, or run selected.

Checks triggered by agents and by users are visually attributable but share the same result schema.

### Artifacts

Artifacts have type, provenance, size, timestamp, and retention state.

Types include screenshot, log excerpt, patch, test report, trace, generated file, recording, and diagnostic bundle. Artifact rows should open in-place where possible; external open is secondary.

### Usage/cost

Usage is both a live meter and an investigative surface.

Default overview order:

1. current spend across running tasks;
2. attention states such as caps/rate limits;
3. per-task cost table;
4. per-model latency/cost comparison;
5. token mix and cache behavior.

Numbers use tabular figures and stable units. Cost precision adapts: cents for small amounts, no false precision beyond provider data.

### Settings and provider onboarding

Settings are split into User and Project scopes. Provider onboarding is a first-class settings flow in P0:

1. choose provider family using the matrix owned by `docs/PROVIDERS.md`;
2. add credentials through user-level secret storage;
3. test key/connectivity/executable before marking the account ready;
4. expose repair states for missing, invalid, expired, unreachable, rate-limited, unverified or changed runtime credentials/executables.

Onboarding states are `no provider`, `key missing`, `key untested`, `key test failed`, `local runtime offline`, `CLI runtime missing/unverified`, `repair needed` and `ready`.

User settings: themes, keybindings, default providers, pinned models, global budgets, plugin trust.
Project settings: project provider defaults, task budgets, permissions, checks, terminal defaults, MCP servers, skills; browser defaults are P1.

Every scoped setting displays inheritance and an easy reset-to-inherited action.

### P0 operational component anatomy

These anatomies are implementation requirements, not optional polish.

#### Task row

A task row contains status glyph+text, title, worker/runtime identity, current activity, elapsed time, heartbeat age, cost state, dependency/blocked reason, dirty/check-failure count, attention count and one contextual primary action. Rows remain dense: 32px default, 28px compact.

#### Approval card

An approval card contains actor, exact operation/capability, scope chips for paths/commands/hosts/secret references, blast radius, whether data leaves the machine, expiry/duration, evidence links and `allow once` / `allow session` / `allow workspace` / `deny` actions. Destructive operations use a focused confirmation sheet. The exact action must be visible; keyboard approval never acts on an unseen operation.

#### Provider chip

A provider chip contains provider family, model short name, auth/health state, TTFT/latency when known, cost state (`reported`, `est.`, `unknown`, `subscription`, `quota`), budget state and cancellation state. It links to provider details/repair rather than hiding errors in a tooltip only.

#### Command palette

The palette contains search field, grouped commands, keybinding labels, context availability from `when` expressions, danger markers, recent commands and result count. Disabled dangerous commands explain what context or approval is missing instead of vanishing without trace.

#### Attention/review inbox

The inbox groups approvals, escalations, conflicts, crashes, budget events and recovery decisions. Each row shows task link, age, severity, requested decision and evidence count. Next/previous keyboard navigation must cycle visible items without stealing composer focus unexpectedly.

#### Empty states

An empty state has one sentence naming what the surface shows, one sentence explaining why it is empty, and one safe primary action. There are no decorative illustrations or generic “nothing here” copy.

#### Onboarding and repair states

First-run/provider states are represented as real UI fixtures: no project, project opened/no provider, key missing, key untested, test failed, invalid/expired credentials, endpoint unreachable, local runtime offline, CLI runtime missing/unverified, executable hash/version changed, repair needed and ready. Every repair state has a next safe action.

#### Recovery states

Recovery UI covers clean app restart, core crash reconciliation, orphaned worker/process, interrupted stream, unknown effectful operation, incomplete worktree creation/removal and interrupted checkpoint restore. Unknown effects require user inspection/decision; they are never silently retried.

### Responsive geometry summary

P0 minimum useful window is 760×480 CSS px. The main surface minimum visible width is 420px. When space is insufficient, collapse the navigator to rail first, hide the inspector second, and collapse the bottom console third. Do not squeeze the main surface below minimum or rely on horizontal shell scrolling. Below the minimum window, prioritize cancellation and attention access.

## 9. State matrix

| State | Visual treatment | Required copy/data | Primary action |
|---|---|---|---|
| Empty | compact illustration-free empty panel with one clear action | what this surface shows and why it is empty | create/open/run relevant object |
| Loading | skeleton rows matching final layout | what is loading if slow | none unless cancellable |
| Streaming | cyan progress rule/caret, live metrics, pulsing status dot | provider, model, elapsed, cost, first-byte state | cancel |
| Cancelling | amber transitional label, controls disabled except details | cancellation target and elapsed cancel time | force stop after timeout |
| Failed | red/danger card, exact error class, preserved partial output | error, retryability, failed step, log link | retry, inspect, reassign |
| Rate-limited | amber wait state with countdown | provider, retry time, limit scope if known | switch model, cancel wait |
| Budget-exceeded | amber/red cap meter depending hard/soft | cap scope, spend, estimated next cost | raise cap, switch model, cancel |
| Offline | neutral/grey connectivity badge, queued operations visible | last successful connection time | retry, work offline where safe |
| Merge conflict | red conflict markers and dedicated conflict list | conflicting files/hunks, branches/worktrees involved | open resolver, abort merge |
| Crashed worker | red worker row with skull-like status avoided; use crash icon/text | exit signal/error, last heartbeat, last checkpoint | resume, restart, inspect log, reassign |
| Waiting:user | amber attention card | exact question/input needed | reply, approve, deny |
| Waiting:dependency | neutral/amber dependency chip | blocking task and elapsed time | open blocker, override if permitted |
| Provisioning | blue/neutral setup state | current step: worktree, runtime, auth, indexing | cancel provisioning |
| Provider untested | neutral provider chip with warning text | provider family, account label, last test state | test key/connection, edit account |
| Provider repair needed | amber/red depending whether work is blocked | exact missing/invalid/expired/changed credential or executable state | replace key, reverify executable, retry, switch provider |
| App restart recovery | neutral recovery inbox item | reconciliation result and affected tasks | inspect, resume safe work |
| Orphaned worker | red/amber recovery card depending process evidence | process, task, worktree, last heartbeat | stop, reattach only if generation matches, quarantine |
| Interrupted stream | amber transcript boundary card | partial output state, provider/runtime, last sequence | start new turn, inspect evidence |
| Unknown side effect | red recovery escalation | operation journal state and why retry is unsafe | inspect, restore checkpoint, cancel |

Loading skeletons should use real row geometry. Spinners are only acceptable for short indeterminate operations under 1s or as part of a smaller status icon.

### UI labels to durable states

UI labels are presentations, not independent state machines. The mapping is explicit:

| UI label | Durable source of truth |
|---|---|
| Streaming | `turn.status = streaming` |
| Cancelling | `turn.status = cancelling`, or `worker.status = stopping` when process shutdown is the visible target |
| Failed | `turn/task/worker.status = failed` with typed error envelope |
| Rate-limited | provider health/error `rate-limited`; not a task status by itself |
| Budget-exceeded | escalation kind `budget-exceeded`; task becomes `blocked` only while awaiting user decision |
| Waiting:user | `worker.status = waiting_input` plus an open `input-needed` or `permission-needed` escalation |
| Waiting:dependency | `task.status = blocked` plus dependency edge metadata |
| Provisioning | `task.status = provisioning` |
| Crashed worker | `worker.status = lost` when contact/generation is uncertain, `failed` when exit evidence is known |
| Provider untested/repair needed | provider account health/auth probe state, not task state |
| App restart recovery / interrupted stream / unknown side effect | recovery projection state plus `recovery-decision` escalation when user input is required |
| Merge conflict | Git/worktree conflict metadata, not a task status by itself |

Frontend code must not invent parallel durable strings such as `cancelling-task` or `budget_exceeded` in shared events. Use the schema/state-machine values above and map them to labels in one presentation helper.

## 10. Theme system

The token source is `design/tokens.json`.

### Token layers

1. **Primitive values** — hex colors, spacing numbers, font sizes, durations.
2. **Theme colors** — semantic color slots for dark and light variants.
3. **Component mappings** — component-level aliases that reference semantic slots.
4. **User custom themes** — validated overrides against the same schema.

React/TypeScript should consume semantic names, never raw hex values. A component should ask for `color.bg.raised`, `color.text.secondary`, or `color.status.running`, not `#101922`.

### CSS variable mapping

Use the canonical deterministic algorithm from `docs/P0-SPEC-ADDENDUM.md`. Remove theme/shared storage wrappers, keep the semantic namespace, kebab-case camelCase segments, join dot segments with hyphens, and prefix with `--gm-`:

```text
color.bg.app                         → --gm-color-bg-app
color.text.secondary                 → --gm-color-text-secondary
color.accent.primaryHover            → --gm-color-accent-primary-hover
spacing.3                            → --gm-spacing-3
size.row.default                     → --gm-size-row-default
typography.size.body                 → --gm-typography-size-body
typography.lineHeight.body           → --gm-typography-line-height-body
motion.duration.fast                 → --gm-motion-duration-fast
zIndex.commandPalette                → --gm-z-index-command-palette
component.button.primary.background  → --gm-component-button-primary-background
```

The older mixed forms `--gm-text-body` and `--gm-text-body-size` are invalid. Theme selection sets `data-theme="dark"` or `data-theme="light"` on the root. Custom themes use `data-theme="custom:<id>"` after validation.

### Theme requirements

- Dark is the primary design target, not an inverted light theme.
- Light must be equally usable in daylight and preserve the same semantic mapping.
- User themes must pass contrast validation for text, focus, borders, and semantic state pairs before activation.
- Theme switching must not reload the app or lose streaming state.
- Terminal and editor syntax colors derive from theme tokens but can have user overrides.
- High-contrast variants can be added as additional themes without changing component code.
- Density scaling is a user theme control (`0.875` compact, `1` default, `1.125` comfortable) applied to row/control/spacing tokens during generation, with accessibility hit-target floors preserved.
- Font scaling is separate (`0.92` small, `1` default, `1.12` large) and applies to typography size/line-height tokens, not ad hoc component multipliers.
- Fonts are local-first. Preferred fonts may be bundled/installed locally, but no network font download is required; missing fonts fall back to system sans/mono using the fallback chain in `design/tokens.json`.
- Contrast validation uses explicit semantic foreground/background pairs defined in `docs/P0-SPEC-ADDENDUM.md`; failed themes do not activate.

## 11. Accessibility requirements

### Contrast

- Normal body text: WCAG AA 4.5:1 minimum.
- Large text and primary numerals: 3:1 minimum.
- Interactive component boundaries and focus indicators: 3:1 minimum against adjacent surfaces.
- Disabled text may be lower contrast but must not carry essential meaning.

### Focus order

Default focus order:

1. command/status strip;
2. left navigator;
3. main surface toolbar;
4. main content;
5. composer or primary editor/input;
6. inspector;
7. bottom console.

`F6` and `Shift+F6` cycle major regions. `Tab` moves within a region. Focus never jumps into a streaming popover or notification automatically unless it requires immediate destructive approval.

Focus rings are always visible for keyboard users and use the focus token plus a 2px outer ring. Do not remove outlines without replacement.

### Keyboard operation

Every core action must be keyboard reachable:

- create/open/filter tasks;
- send and cancel turns;
- approve/deny/reassign gates;
- switch provider/model;
- navigate files/diffs/checks/artifacts;
- control terminal surfaces in P0 and browser surfaces in P1;
- resize or collapse panes.

The full map lives in `design/keyboard-map.md`.

### Reduced motion

When reduced motion is enabled:

- replace sliding panel motion with instant visibility changes;
- replace pulsing status dots with static shapes plus text;
- disable skeleton shimmer and use static placeholders;
- keep only essential opacity fades under 80ms or remove them entirely.

### Screen readers and live output

- Streaming regions use polite live updates with throttled summaries, not character-by-character announcements.
- Status transitions are announced once with task title and state.
- Terminal output is not globally announced; users can inspect it deliberately.
- Evidence and check completion are announced as concise events.
- Icons have accessible names or are hidden when redundant with text.

### Density and target size

Default desktop density uses 32px rows and 24px minimum hit targets. Compact density may use 28px rows but never below 20px hit targets. Resize handles use at least 6px hit areas even if visually 1px.

## 12. Microinteractions and visual rhythm

### Timing personality

Fast, precise, and physically restrained.

- hover feedback: 40–80ms;
- press feedback: immediate, 1px translate or 4% darkening;
- panel resize: direct manipulation without transition;
- popover/menu entry: 90–120ms;
- state color transition: 120ms;
- task completion: one 180ms check/ring settle, no confetti;
- destructive attention: no flashing; persistent banner/card instead.

Use motion to explain causality: a new artifact slides from the tool row that created it; a dependency unblock pulses once on the dependent task; a cancellation collapses the stream into a preserved partial state.

### Scanning rhythm

- 4px base grid;
- 8px standard control gap;
- 12px compact section padding;
- 16px major section separation;
- 24px page-level separation;
- consistent 6px radius for panels and 4px for controls;
- hairline separators instead of heavy card borders.

### Speed cues

The product should feel fast even before data arrives:

- command palette opens in under 50ms from cached index;
- keyboard navigation updates selection immediately and loads details asynchronously;
- task rows are virtualized after roughly 100 rows;
- streaming text uses incremental rendering and avoids full-list reflow;
- latency/cost numerals use fixed-width figures and do not jitter;
- optimistic UI is allowed only for local reversible operations, never for provider success or test results.

## 13. Copy tone

Copy is terse, operational, and honest.

Use:

- “Retrying in 42s”
- “Stopped after 2 files changed”
- “Waiting for approval to run `rm -rf .cache`”
- “Provider returned rate limit”

Avoid:

- “Oops!”
- “The AI is thinking”
- “Magic”
- anthropomorphic worker names as the primary model of state
- success copy without evidence

## 14. Implementation guidance

### Component inventory needed for first UI

Core primitives:

- AppShell, Pane, PaneHeader, ResizeHandle;
- CommandStrip / StatusStrip;
- Button, IconButton, Chip, Badge, StatusDot, Meter;
- CommandPalette, Menu, Popover, Tooltip, Dialog/Sheet;
- Tree, VirtualList, Table, Tabs;
- EmptyState, ErrorState, SkeletonRows;
- ApprovalCard, EscalationCard, WorkerRow, TaskRow;
- ProviderChip, ModelSwitcher, BudgetMeter;
- EvidenceCard, ArtifactRow, CheckRow;
- DiffFileList, DiffHunk, EditorPane, TerminalPane; BrowserPane is P1 and may exist in P0 only as a disabled placeholder.

### Data requirements the UI should not invent

The frontend needs real fields for:

- task state, substate, blocked reason, dependency IDs;
- worker parent/child relationship, heartbeat, process status;
- turn provider/model, tokens, latency, cost, cancellation state;
- check command, exit state, duration, log pointer;
- artifact provenance and local path/URI;
- budget scope, type, amount, current spend;
- provider health and retry time;
- merge conflict file/hunk state.

If a field is unavailable, hide it or label it unavailable; do not mock it.

### Build order recommendation

1. App shell, generated theme tokens, keyboard focus regions.
2. Project/task list with real state model.
3. Active thread with streaming/cancellation, composer and transcript semantics.
4. Provider onboarding/test/repair, provider chip, model switcher, live usage meter.
5. Task inspector with workers, dependencies, attention cards and recovery inbox.
6. Diff/checks/evidence review surface.
7. Terminal/files/editor integration.
8. Usage investigative surface. Browser/artifact surfaces remain disabled P1/P2 placeholders.

### Implementation guardrails

- No hardcoded colors in components.
- No layout-dependent business logic; state comes from core services.
- No keyboard shortcut may require pointer hover discovery; expose shortcut labels in menus/palette.
- Do not block the main UI on provider responses or Git operations.
- Preserve user input continuously; switching panels or receiving stream events must not lose composer drafts.

## 15. Highest-impact decisions encoded here

1. godmode is orchestration-first: task control, evidence, and decisions lead; chat is subordinate.
2. The shell is persistent and mode-based, but P0 has one primary surface with tabs; split main layouts are P1.
3. Cancellation, waiting reasons, escalation, review gates, provider repair and crash recovery are explicit state objects with dedicated UX.
4. Provider/model choice is scoped, measurable, pinnable, and budget-aware; silent model swaps and fake cost precision are forbidden.
5. The visual identity is an original dark-first “field console” built on deterministic semantic tokens and restrained motion, not generic AI styling.
