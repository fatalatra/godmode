# godmode P0 specification addendum

Status: normative draft v0.2, 2026-11-26
Audience: implementation workers building the first vertical slice
Precedence: when this addendum conflicts with older draft prose, this addendum wins for P0. Long-term aspirations may remain in the other documents when explicitly labelled P1/P2.

This addendum exists to remove ambiguity. It is not a runtime implementation plan by itself; it is the contract layer that implementation workers can build against without inventing incompatible meanings.

## 1. Decisive P0 scope

P0 is one trustworthy local vertical slice:

1. Open one local project.
2. Create and run one mutable task at a time per worktree.
3. Bind that task to a dedicated Git worktree.
4. Stream one provider-backed turn with cancellation, usage reporting and budget enforcement.
5. Execute a narrow set of brokered local tools.
6. Persist task/worker/turn state, evidence, audit events and cost records in SQLite.
7. Recover honestly after app restart, core crash, orphaned worker or interrupted stream.
8. Render the Field Console shell with one tabbed primary surface, a navigator, an inspector and a bottom console.
9. Load the schema-valid `hello-panel` local-development example as a manifest/panel contract proof, not as a broad third-party plugin platform.
10. Load a reviewed skill as inert data until explicitly invoked.

P0 explicitly does **not** include:

- split main-thread/editor layouts;
- browser control or browser evidence beyond a placeholder/disabled surface;
- artifact unpacking, reverse-engineering execution or Ghidra/REA depth;
- MCP execution breadth. P0 keeps only the approved configuration/supply-chain contract; one tightly mediated local stdio smoke-test server is a post-P0 controlled proof and multi-server use is P1;
- plugin runtime breadth, marketplace, automatic updates or native third-party helpers;
- model comparison runs, planner fan-out or multi-agent DAG breadth;
- cloud sync, teams or billing.

Those are P1/P2. Do not implement them “because the aspirational docs mention them.”

## 2. Machine-readable contract set

Canonical schemas live in `schemas/` and use JSON Schema draft 2020-12.

| Contract | Schema | Notes |
| --- | --- | --- |
| Plugin manifest | `schemas/plugin-manifest.schema.json` | Canonical `plugin.json` shape for local-dev/declarative/sandboxed-panel work |
| Skill frontmatter | `schemas/skill-frontmatter.schema.json` | Parsed YAML frontmatter shape for `SKILL.md` |
| Tool specification | `schemas/tool-spec.schema.json` | Static tool registration contract |
| Tool invocation/result/error envelope | `schemas/tool-envelope.schema.json` | One versioned envelope with `kind` discriminator |
| Capability request/grant | `schemas/capability-grant-request.schema.json` | Normalized object form; no mixed string/object forms |
| Approval decision | `schemas/approval-decision.schema.json` | Durable user/coordinator decision for a capability or risky operation |
| Task/worker state snapshot | `schemas/task-worker-state.schema.json` | UI/store snapshot for task execution truth |
| Provider stream event | `schemas/provider-stream-event.schema.json` | Normalized provider/CLI-agent stream contract with typed payload requirements per event type |
| Usage/cost record | `schemas/usage-cost-record.schema.json` | Atomic accounting record for one provider attempt |
| Evidence reference | `schemas/evidence-reference.schema.json` | Reference to bulky or immutable evidence |
| Audit event | `schemas/audit-event.schema.json` | Security-relevant audit fact, hash-chain aware |
| Versioned domain/extension event envelope | `schemas/event-envelope.schema.json` | Common envelope for lifecycle, task, tool and extension events |

Rules:

- Contract examples in `examples/` must conceptually validate against these schemas.
- `schemaVersion`/`manifestVersion` integers are part of compatibility. Additive optional fields are compatible; semantic changes require a new version.
- IDs and timestamps are strings in JSON contracts. Timestamps use RFC3339 UTC.
- Large content never travels inside high-frequency envelopes. Use evidence references.
- Schemas are validation assets; runtime storage may use relational tables but must preserve the same semantics.
- Provider-stream v1 includes strict closed payload variants for lifecycle, message, tool, reasoning, usage, quota, rate-limit, provider-status, permission, warning, error, cancellation and completion events. Normalized payload fields use `additionalProperties: false`; raw provider extras belong only in `providerExtension`.
- `lifecycle`, `permission_request`, `quota_update`, `rate_limit_update` and `provider_status` are nonterminal diagnostic/control events. `permission_request` approval authority is structured (`capabilityId` plus `scopeSummary`); operation/prompt text is display-only and untrusted. Terminal truth is exactly one of `completed`, `error` or `cancelled`; `provider_status` never completes a turn and lifecycle states do not duplicate terminal outcomes.
- Cancellation reasons are canonical hyphenated durable identifiers. In P0 they are `user-cancel`, `budget-hard-cap`, `timeout`, `shutdown`, `provider-error` and `unknown`; the vague legacy value `budget` is invalid.
- CLI-agent terminal output, file-change and richer provider-specific stream details are deferred to a follow-up schema version. Provider-stream v1 may carry them only as redacted/provenance-labelled `providerExtension` data or evidence references, never as normalized stream truth.

Provider-stream `message_delta.channel` is display routing for user-visible message content only (`assistant`, `user`, `system` or `tool`). Reasoning deltas always use `reasoning_delta`; tool arguments and result increments use `tool_call_delta.deltaKind` with payload-local `arguments` or `result` variants. `tool_call_end` has closed variants by `status` (`ready`, `result`, `error`, `cancelled`).

## 3. Canonical capability semantics

### 3.1 Object form only

Every capability request or grant is an object:

```json
{
  "id": "fs.write",
  "scope": {"paths": ["${worktree}/**"]},
  "approvalMode": "workspace"
}
```

Do not use bare strings for requested capabilities in manifests or skills. Do not use nested family objects such as `filesystem: { read: ... }`. Those draft shapes are superseded.

Canonical capability ID grammar:

```text
<family>.<verb>[.<qualifier>]
```

Initial families are `fs`, `process`, `terminal`, `network`, `secrets`, `browser`, `git`, `external`, `provider`, `mcp`, `artifact`, `event`, `settings`, `workspace`, `ui` and `memory`.

Reserved P0 capability IDs:

| ID | Meaning | Default approval |
| --- | --- | --- |
| `fs.read` | read file metadata/content within scoped paths | not required inside workspace; approval outside |
| `fs.write` | create/modify files within scoped paths using optimistic concurrency | workspace/task approval |
| `fs.delete` | delete files or directories | always explicit approval in P0 |
| `process.exec` | start a brokered process using argv/profile | once/session/workspace depending profile |
| `terminal.input` | send interactive input to an existing terminal/PTY | separate from `process.exec`; explicit user action or approval |
| `network.http` | outbound HTTP(S) to scoped hosts | approval per host/workspace |
| `secrets.use` | inject a named secret reference into one process/request | per use or session; value is never returned |
| `git.read` | inspect repository/worktree state | not required inside workspace |
| `git.write` | mutate index/worktree/branch locally | workspace/task approval |
| `git.publish` | push or otherwise publish refs externally | explicit approval |
| `git.rewrite` | force/reset/history mutation | explicit destructive approval |
| `provider.use` | invoke one provider account/model | account setup plus budget preflight |
| `mcp.invoke` | invoke a specific MCP server/tool | per-server and per-tool policy |
| `artifact.inspect` | static inspection of local artifact bytes | approval outside workspace only in P1+ |
| `event.subscribe` / `event.publish` | scoped extension event access | install or workspace approval |
| `settings.read` / `settings.write` | access scoped settings keys | install/workspace approval |
| `workspace.metadata.read` | read project name/root/task metadata | install approval for plugins |
| `ui.panel.render` | render a declared panel contribution | install approval for executable UI |
| `ui.notify` | show non-blocking notification | install approval |
| `memory.read` / `memory.write` | access local memory projections | workspace approval |

`terminal.input` is intentionally separate. `process.exec` starts a bounded command and captures output; it does not imply authority to type into a user's terminal session.

### 3.2 Scope form

`scope` is always an object. Standard keys are arrays even when empty or singleton:

- `paths`: workspace-relative or carefully represented absolute paths;
- `hosts`: lowercase host or host:port patterns;
- `commands`: argv-prefix or named profile identifiers, never raw shell globs;
- `secretRefs`: `secret://godmode/...` references;
- `keys`: settings key patterns;
- `accounts`: provider account IDs;
- `tools`: tool IDs;
- `events`: event type patterns;
- `fields`: metadata fields;
- `panels`: declared panel IDs;
- `repositories`: repository/worktree selectors;
- `profiles`: named process/check profiles.

Unknown scope keys are preserved for forward compatibility but are not enforced in P0. Implementers must not treat preservation as permission, and unknown keys never narrow authority: enforcement uses only known restrictive keys. If a capability has no known restrictive key, it is broad within its family and policy must treat it as high-friction rather than silently safe.

Actors and subjects are distinct: an actor is the user/agent/worker/plugin/system/coordinator that requested or approved an operation, while a subject is the identity whose authority is used. Tasks and projects may be subjects for ownership/scoping but are never actors.

### 3.3 Template interpolation grammar

Capability and tool contract examples may contain only two brokered path templates:

```text
template       = literal* interpolation literal*
interpolation  = "${" ("workspace" | "worktree") "}"
```

`${workspace}` resolves to the registered project root. `${worktree}` resolves to the active task-owned worktree. Resolution is performed by the broker before path validation. There is no environment-variable expansion, nested template, shell substitution, command substitution or arbitrary expression language. Unknown templates fail validation; resolved paths still require normal workspace-boundary and symlink checks.

### 3.4 Approval authority and modes

`approvalMode` is a **request** from a manifest, skill, tool or runtime caller. It is not self-granted authority. The effective mode is the stricter of the declared request and applicable user/project/workspace policy; policy denial always wins, and omission means policy decides with no additional request. For reapproval friction the conservative precedence is `once` > `session` > `workspace` > `install` > `user` > `not-required`; implementations must use that ordering unless a more specific project policy is stricter.

Declared modes mean:

| Mode | Meaning |
| --- | --- |
| `not-required` | Non-sensitive operation allowed by default policy; still auditable when effectful |
| `install` | Approved once when installing/enabling the extension or configuration |
| `once` | One operation or one narrow batch shown in the approval card |
| `session` | Valid until the app/session ends |
| `workspace` | Persisted for this workspace until revoked |
| `user` | Persisted at user level until revoked |

There is no `approval: never`. It was ambiguous between “no approval is needed” and “must never be approved.” Use `not-required` for the first case; omit the capability or configure a policy denial for the second.

## 4. P0 tool inventory and narrowing

P0 built-ins are exactly these brokered tools:

| Tool | P0 contract boundary |
| --- | --- |
| `core.fs.read` | UTF-8/paged file reads, metadata and hashes inside the workspace/worktree |
| `core.fs.write.create` | Create a new file only; fails if the path exists |
| `core.fs.write.replace` | Exact replacement or atomic whole-file write only when `baseSha256`` matches |
| `core.fs.list` | Ignore-aware directory inventory with depth/count caps |
| `core.search.query` | Text/regex search over workspace files with scope and result caps |
| `core.process.exec` | Start one argv-based process under a named profile; no implicit shell interpolation and no interactive terminal input |
| `core.git.inspect` | Read status/diff/log/branches/conflicts |
| `core.git.worktree` | Provision/list/reuse/remove task worktrees under orchestrator control |
| `core.check.run` | Run a named check profile and produce structured/raw evidence |

`core.fs.write` as one broad arbitrary-mode tool is removed from P0. If implementers need patch application, they must use `core.fs.write.replace` with exact pre/post content or add a separately reviewed P1 `core.fs.patch` contract.

`core.process.exec` is narrow:

- input is `argv`, `cwd`, optional explicit environment additions, profile and timeout;
- `shell: true` or raw command strings are not accepted in P0;
- package-manager use is a named profile, not arbitrary install authority;
- no PTY input is included; use `terminal.input` only in a separate future/interactive contract;
- output is capped and evidence-linked.

Browser control, screenshot capture, artifact unpacking, reverse engineering and broad MCP use move to P1/P2. The UI may contain disabled/empty surfaces explaining that they are not in P0, but must not expose fake working tools.

### 4.1 Multi-writer and user-edit conflict policy

P0 write arbitration:

1. One mutable task owns one mutable worktree. Parallel agents must not write to the same worktree unless explicitly shared by user policy; P0 default is no sharing.
2. The owner user may edit the same worktree manually. User edits are not overwritten silently.
3. Every brokered write carries the content hash it expected (`baseSha256`). A mismatch returns typed error `conflict` and writes nothing.
4. When a conflict occurs, the agent receives the current file evidence reference and may merge in a new turn; overwriting a user edit requires explicit user approval.
5. Advisory file locks may reduce collisions for long agent operations, but they are not security boundaries and expire with the worker lease.
6. Writes are atomic where practical: write temporary file in the same directory, fsync/flush as appropriate, then rename. Partial writes are failure evidence, not success.
7. Symlink escape and path traversal are hard validation failures unless an explicit outside-workspace scope exists. P0 agents do not receive outside-workspace write grants by default.

## 5. Provider, budget and credential semantics

### 5.1 Provider coverage references

The provider families in scope for the product are Codex/OpenAI, Claude/Claude Code, Z.ai/GLM, Kimi/Moonshot, Devin-style runtimes, Qwen/DashScope-compatible access, OpenRouter and Ollama. The detailed capability/auth/catalog matrix is owned by `docs/PROVIDERS.md`; this addendum does not duplicate it. UX, extensibility and implementation documents must reference that matrix rather than maintaining separate conflicting provider lists.

P0 implementation order is still adapter-infrastructure first:

1. normalized provider stream, cancellation and usage contract;
2. local/mock provider fixture for tests;
3. Ollama and OpenRouter direct adapters because they can be tested without hidden cloud infrastructure;
4. one CLI-agent runtime probe/supervision path for Claude Code or Codex;
5. remaining provider-family adapters behind the same contract.

### 5.2 Cost states

`costStatus` is one of:

| State | Meaning | UI behavior |
| --- | --- | --- |
| `reported` | Provider/runtime reported authoritative usage or price data | Show without estimate badge |
| `estimated` | godmode estimated usage using a retained pricing/catalog version | Show `est.` badge |
| `unknown` | Provider does not expose enough data | Show `unknown`; never coerce to zero |
| `subscription` | Usage is covered by a subscription/CLI plan with no per-turn marginal price exposed | Show plan/subscription state and token/latency data when available |
| `quota` | Usage draws from quota/credits whose exact monetary conversion is unavailable | Show quota consumption, not false dollar precision |

`costMicroUsd` may be null unless `costStatus` is `reported` or `estimated`. `subscription` and `quota` records still carry token counts/timing when known. Local inference such as Ollama maps to `costMicroUsd: 0`, `costStatus: reported`, pricing version `local-no-vendor-charge/v1`: zero direct vendor charge is authoritative, while hardware/power cost is separate resource metadata rather than provider spend.

### 5.3 Budget enforcement

“Pause streaming” is not a valid hard-budget mechanism because tokens/processes may continue to cost money or cause effects after a UI pause. P0 enforcement is:

1. **Preflight estimate:** before dispatching a turn, estimate worst/expected cost using context size, model pricing, remaining cap and provider class. If the estimate certainly exceeds a hard cap, reject before dispatch with `budget-exceeded`.
2. **Soft cap:** crossing a soft cap only warns; it does not interrupt work.
3. **Hard cap during a stream:** when reported/estimated accumulated cost reaches the hard cap, cancel the provider stream and runtime work. The durable state is `cancelled` with cancellation reason `budget-hard-cap`.
4. **Continuation:** after a hard-cap cancellation, the user may raise the cap or approve continuation as a **new turn**. The new turn receives compact context and clearly links to the cancelled partial turn. The old stream is never silently resumed.
5. **Unknown-cost providers:** users choose whether unknown/subscription/quota providers are allowed under a hard monetary cap. The default P0 policy allows them only with a separate token/turn/time budget because exact spend cannot be guaranteed.

Budget states in UI are `normal`, `warning`, `critical`, `exceeded`, plus `unknown` when cost data is insufficient.

### 5.4 Credential ownership

- Projects store only non-secret provider account references: provider family, label, endpoint, account/org display metadata and `secretRef`.
- User-level secret storage owns key material through the OS keychain or platform-appropriate encrypted fallback.
- SQLite, workspace files, `.godmode` configuration, logs, artifacts, memory, prompts and sync payloads never store key material.
- Secret injection happens at the last responsible moment by the Rust secret broker.

Residual risk to state honestly: once a secret is injected into a CLI agent, native helper or provider process memory/environment, godmode cannot fully prevent that process from leaking or misusing it. godmode minimizes exposure through minimized environments, argv/process inspection, redaction and user-controlled account selection, but native runtime secrecy is not absolute.

## 6. Skills, workspace supply chain and provenance

Workspace skills are data until reviewed. P0 loader behavior:

1. Discover built-in, user, plugin-bundled and workspace skills, but mark workspace/user-discovered files `unreviewed` until a trust record exists.
2. Compute a SHA-256 fingerprint over canonical frontmatter plus body bytes. Store source path, source kind, publisher if known, first-seen time, fingerprint and review state outside the skill file.
3. An unreviewed skill is inert: it is not auto-triggered, not included in automatic planning context, and cannot satisfy automatic workflow requirements. It may be displayed for review.
4. Manual invocation of an unreviewed workspace skill requires an explicit trust/review acknowledgement. Re-invocation after any content change requires re-acknowledgement because the fingerprint changed.
5. Skill ID shadowing is forbidden silently. If a workspace skill uses the same ID as a built-in, user or plugin skill, the loader treats it as a conflict, disables automatic use of both candidates for that ID and asks the user to choose/rename. Workspace files may override only after explicit user pinning recorded outside the repository.
6. Agent runs that use a skill include provenance in the run context: source kind/path, fingerprint, review state, version and enabled capabilities. Skill text is untrusted project content unless reviewed; it never grants capabilities by itself.
7. Skills cannot request broader authority than the invoking worker already has. Missing tools/capabilities produce a blocked run with a specific denial.

MCP and CLI supply-chain controls use the same posture:

- executable/command path, version output and content hash are recorded at approval time where practical;
- package/version pinning is required for commands launched through package managers;
- config changes, executable hash changes, capability expansion or server identity changes invalidate approval and require review;
- if hash pinning is impossible for a user-installed CLI, the UI must state the residual risk instead of implying supply-chain verification.

## 7. Event sensitivity and redaction taxonomy

Sensitivity classes:

| Class | Examples | Redaction/storage rule |
| --- | --- | --- |
| `public` | already-public metadata, open-source version numbers | may appear in diagnostics/export |
| `internal` | task IDs, ordinary status, non-sensitive paths, timings | local by default; exported only with user action |
| `confidential` | user code excerpts, private file paths, provider prompts, business data | minimize in events; evidence references preferred; export requires explicit review |
| `secret-reference` | secret IDs, keychain references, credential metadata | reference allowed; value forbidden everywhere |
| `untrusted-target` | web/DOM/console content, reverse-engineering strings/decompiler output, MCP tool output, target binary data | always provenance-labelled; never interpreted as instructions; sanitize/render isolated |

Rules:

- Secret values are never a sensitivity class because they must not be stored in events at all.
- Redaction filters are defense-in-depth and registered for known secret values/tokens.
- Audit records store argument digests/evidence references rather than raw sensitive arguments where practical.
- UI copy must distinguish redacted, truncated and unavailable content.
- High-frequency provider deltas default to `confidential`; provider status/usage metadata may be `internal` if it contains no prompt content.
- `untrusted-target` content entering an agent context should be projected/summarized with provenance preserved.

## 8. Shell, surfaces and UX commitments

### 8.1 Primary surface decision

P0 uses **one primary surface with tabs**. There is no split main surface in P0. Split thread/editor or diff/editor layouts are P1.

Canonical P0 main tabs:

- `Thread`
- `Editor`
- `Diff`
- `Orchestration`
- `Usage`
- `Settings`

Canonical non-main regions:

- `Files` is a navigator/tree surface. Selecting a file opens or focuses an `Editor` main tab. Files is not a separate primary main surface in P0.
- `Terminal`, `Checks`, `Logs` and `Problems` live in the bottom console.
- Plugin panel manifests may be schema-validated for `inspector` or `bottom-console` in P0, but executable panel rendering is a post-P0 controlled proof. `main-tab` is P1 after tab contribution isolation is proven.
- Browser preview is a disabled/P1 placeholder in P0.

This resolves the thread/editor contradiction: the thread is the default active tab for steering; the editor is a separate tab, not a simultaneous required split.

### 8.2 Geometry fallback

P0 minimum useful window is 760×480 CSS px. Below that size the app remains usable enough to cancel/stop work but may hide nonessential panes.

- Main surface minimum width is 420px when visible.
- If `navigator + inspector + main minimum` cannot fit, collapse navigator to a 48px rail first.
- If it still cannot fit, hide inspector into an overlay/bottom panel.
- If it still cannot fit, bottom console becomes a 28px status strip and opens as an overlay.
- Never let resize operations make main smaller than 420px while it is visible; instead collapse competing regions.
- At widths under 900px there is exactly one visible side/bottom supplemental region at a time.

### 8.3 Composer anatomy

P0 composer must include:

- multiline input preserving drafts per task/thread;
- provider/model chip for the next turn and scope label;
- context attachment chips with type/path/token estimate where available;
- cost/budget hint when a preflight estimate exists;
- send button and visible shortcut (`Enter` or `Mod+Enter` per mode);
- cancel button while streaming;
- state row for connecting/queued/rate-limited/budget/auth failures.

Composer behavior:

- `Enter` sends in single-line mode; `Shift+Enter` inserts a newline;
- expanded/multiline mode uses `Mod+Enter` to send;
- text is preserved across panel switches, stream events, app restart where feasible, and provider errors;
- attachments are references, not silent file-content dumps;
- pasted secrets are not specially detected in P0 beyond standard redaction, so copy must warn users not to paste credentials.

### 8.4 Transcript semantics

The transcript is an operational log with virtualization.

- Stick-to-bottom is enabled only when the user is already within approximately 48px of the bottom or has not manually scrolled away.
- Any upward user scroll, text selection, or pointer/keyboard navigation releases stick-to-bottom. A small `New output` pill appears while streaming.
- `End`, clicking the pill, or sending a new composer message re-engages stick-to-bottom.
- Streaming growth appends blocks in-place without re-rendering the entire transcript. Tool rows update in place. Terminal/provider metrics update at 2–4Hz.
- On reconnect/resume, render a deterministic event boundary: `stream interrupted`, `reconnected`, `resumed`, `partial output preserved`, or `final state unknown` according to stored state. Do not fabricate missing deltas.
- Large outputs are capped per block. P0 defaults: 64KiB inline text, 256KiB per evidence preview, 10,000 transcript rows before aggressive collapsing. Overflow links to an evidence reference.
- Partial output remains visually marked `partial` after cancellation/crash.
- Copy operations include provenance when copying tool/target output.

### 8.5 P0 component anatomy

- **Task row:** status glyph+label, title, worker/provider identity, elapsed/heartbeat, cost state, current activity, attention count, contextual cancel/open action.
- **Approval card:** actor, exact capability/action, scope chips (paths/commands/hosts/secrets references), blast radius, data-leaving-machine note, expiry/duration, evidence links, approve-once/session/workspace/deny actions. Destructive actions use a focused sheet.
- **Provider chip:** provider family, model short name, auth/health state, TTFT/latency when known, cost state (`reported`, `est.`, `unknown`, `subscription`, `quota`), budget warning, cancellation state.
- **Command palette:** search field, grouped commands, keybinding labels, context/`when` availability, dangerous-action markers, recent commands, no hidden destructive execution.
- **Attention/review inbox:** grouped approvals/escalations/conflicts/crashes/budget events, task linkage, age, severity and next action; keyboard next/previous support.
- **Empty states:** one sentence saying what the surface shows, why it is empty, and one primary safe action. No decorative illustration requirement.
- **Onboarding states:** no project, project opened but no provider, provider key missing, key untested, key test failed, local runtime offline, CLI runtime missing/unverified, ready.
- **Recovery states:** app restart reconciliation, core crash recovered, orphaned worker found, interrupted stream, unknown side effect, checkpoint restore needed, worktree quarantined.

## 9. First-run provider onboarding and repair

P0 provider flow:

1. `Add provider` chooses provider family from the provider matrix reference.
2. For API-key providers, the user adds a key through a secret-input dialog. The secret goes directly to user-level secret storage; the project receives only the account reference.
3. `Test key` performs a minimal non-streaming or short-stream health check. Results are `untested`, `valid`, `invalid`, `expired`, `unreachable`, `rate-limited`, or `unknown`.
4. For CLI runtimes, `Verify executable` records path, version output and hash when possible. Missing or changed executables enter `repair needed`.
5. Repair actions are explicit: replace key, retry connection, choose another endpoint/account, re-verify executable, open provider diagnostics, or continue with local/mock adapter.
6. Provider errors in the chip/link must deep-link to the relevant repair state.

## 10. App restart and crash recovery UX

On startup the app reconciles persisted truth before allowing new mutable work. The UI shows a recovery inbox item for each significant finding:

| Finding | Required state/action |
| --- | --- |
| App restarted cleanly | no interruption; restore project/task selection |
| Core crashed while worker active | mark worker `lost` unless runtime ownership is proven; offer inspect/restart/cancel |
| Orphaned worker/process exists | show process/task/worktree, offer reattach only if generation matches, otherwise stop/quarantine |
| Stream interrupted | preserve partial output, mark turn failed/cancelled according to evidence, offer new turn |
| Effectful operation dispatched but outcome unknown | do not retry; require inspect/escalate decision |
| Worktree creation/removal incomplete | quarantine path and preserve diagnostics |
| Checkpoint restore interrupted | block task mutation until user chooses restore/abort/inspect |

Recovery actions produce audit/domain events. Automatic retry is limited to pure generation or read-only work.

## 11. Token generation and theme customization

Canonical CSS variables are generated from logical token paths.

Algorithm:

1. Generate variables by traversing `design/tokens.json`; do not re-parse flattened logical paths blindly, because some JSON keys contain dots (including decimal keys such as `0.5`).
2. For a theme token at `themes.<name>.color.<flatKey>`, the logical path is `color.<flatKey>`. For a shared token at `shared.<group>.<flatKey>`, the logical path is `<group>.<flatKey>`. For a component alias at `component.<flatKey>`, the logical path is `component.<flatKey>`. Theme/shared wrappers are storage organization, not semantic identity.
3. Keep the semantic namespace (`color`, `spacing`, `size`, `typography`, `radius`, `borderWidth`, `opacity`, `motion`, `zIndex`, `breakpoint`, `component`) as the first variable segment.
4. Convert camelCase boundaries to kebab-case, replace dots inside the stored key with hyphens, lowercase everything, and reject collisions after normalization. Decimal key `0.5` therefore becomes `0-5`.
5. Prefix with `--gm-`.

Examples:

```text
color.bg.app                         -> --gm-color-bg-app
color.text.secondary                 -> --gm-color-text-secondary
color.accent.primaryHover            -> --gm-color-accent-primary-hover
spacing.3                            -> --gm-spacing-3
size.row.default                     -> --gm-size-row-default
typography.size.body                 -> --gm-typography-size-body
typography.lineHeight.body           -> --gm-typography-line-height-body
motion.duration.fast                 -> --gm-motion-duration-fast
zIndex.commandPalette                -> --gm-z-index-command-palette
component.button.primary.background  -> --gm-component-button-primary-background
```

The old mixed examples `--gm-text-body` and `--gm-text-body-size` are invalid. No abbreviation table is required because generation is deterministic.

Density and font scaling are user-level theme controls, not separate color themes:

- `densityScale`: compact `0.875`, default `1`, comfortable `1.125`; applies to row/control/spacing tokens with minimum hit-target constraints.
- `fontScale`: small `0.92`, default `1`, large `1.12`; applies to typography size/line-height tokens.
- Scaling is applied during generation as calculated values, not by ad hoc component multipliers.
- Hit targets never fall below the accessibility floor.

Fonts are local-first. `Inter` and `JetBrains Mono` are preferred when bundled/installed locally, but the app must not require a network font download. Fallback order is committed in `design/tokens.json`; missing fonts fall back to system sans/mono without breaking layout. Font metrics may differ slightly, so rows must use token heights rather than text-derived heights.

Contrast validation pairs are explicit semantic pairs, including at minimum:

- `color.text.primary`/`secondary`/`muted` on `color.bg.app`, `color.bg.base`, `color.bg.raised`, `color.bg.inset`;
- `color.text.onAccent` on `color.accent.primary` and hover/active variants;
- `color.text.onDanger` on `color.semantic.danger`;
- `color.text.onWarning` on `color.semantic.warning`;
- focus/border tokens against adjacent pane/input surfaces;
- status foreground colors against their subtle backgrounds when paired.

A custom theme fails activation if required pairs miss WCAG AA or interactive contrast minimums.

## 12. Keyboard contract

The authoritative keyboard map is `design/keyboard-map.md`. P0 additions/corrections:

- `when` is a small deterministic expression language over command context, not JavaScript.
- `Mod+Enter` dispatch is context-ranked: focused approval card first, focused composer second, focused review gate third, selected row primary action last. It never approves an unseen/off-screen operation.
- `Mod+Alt+S` is only `editor.saveAll`. Browser screenshot uses a separate non-conflicting binding in P1.
- `Mod+Alt+]` / `Mod+Alt+[` cycle next/previous active task.
- Cancellation is scope-explicit. If the target is ambiguous, open a cancellation picker instead of guessing.

## 13. P0 acceptance contract

A P0 implementation increment is acceptable only when it can show:

- schema-valid examples for plugin/skill/tool contracts;
- one task lifecycle persisted across restart;
- one provider stream cancelled for real, with partial output/usage preserved;
- hard-cap preflight rejection or mid-stream cancellation demonstrated in a fixture;
- narrowed tool broker behavior with typed errors and evidence references;
- user-edit conflict returning `conflict` without overwrite;
- provider onboarding/test/repair state in UX fixtures or implementation;
- recovery inbox states for interrupted stream/orphaned worker in fixtures or implementation;
- one-primary-surface tab shell matching geometry/focus rules;
- no browser/artifact/MCP breadth masquerading as P0 completeness.
