# godmode tooling and orchestration plan

Status: normative draft v0.2, 2026-11-26
Contract authority: `docs/P0-SPEC-ADDENDUM.md` plus the machine-readable schemas in `schemas/`.

## Purpose

The tool layer is the control plane's hands and senses. It lets users, agents, skills, plugins and MCP servers inspect or affect work through one auditable boundary. P0 optimizes for a trustworthy task lifecycle, not tool breadth.

## Execution architecture

```text
user / agent / skill / plugin / MCP call
        |
        v
Rust tool broker
  parse envelope -> validate input schema -> resolve actor/context
  -> check capability grant -> approval decision when required
  -> execute built-in or approved extension tool
  -> capture evidence -> write result/error + audit event
        |
        v
workspace files, processes, Git worktrees and check runners
```

Non-negotiable broker behavior:

- every call has an actor, project/workspace context, schema-validated input, timeout and idempotency key;
- every mutation produces a diff/evidence reference or an explainable no-op;
- cancellation reaches processes and streams, not just UI rendering;
- secrets are resolved by the secret broker and never serialized into results;
- parallel mutable tasks use separate worktrees and artifact namespaces;
- destructive operations require a checkpoint and explicit approval;
- untrusted output is labelled as data, never instructions.

## Decisive P0 boundary

P0 built-ins are exactly the nine tools below. If a capability is not listed here, it is not required for the P0 vertical slice.

| # | Tool ID | Purpose | Required capabilities | P0 evidence |
| --- | --- | --- | --- | --- |
| 1 | `core.fs.read` | Read UTF-8 text, metadata and paged file ranges | `fs.read` | file hash, byte range, truncation state |
| 2 | `core.fs.write.create` | Create a new file only | `fs.write` | post-write hash, diff reference |
| 3 | `core.fs.write.replace` | Atomic whole-file or exact replacement write | `fs.write` | pre/post hashes, diff reference, conflict error when applicable |
| 4 | `core.fs.list` | Ignore-aware directory inventory | `fs.read` | scanned scope, depth/count caps |
| 5 | `core.search.query` | Text/regex search with paging | `fs.read` | scanned scope, match counts, truncation state |
| 6 | `core.process.exec` | Run one argv-based process under a named profile | `process.exec` | argv digest, cwd, exit code, duration, capped stdout/stderr refs |
| 7 | `core.git.inspect` | Status, diff, log, branch and conflict inspection | `git.read` | patch/diff reference, large-diff truncation state |
| 8 | `core.git.worktree` | Create/list/reuse/remove task worktrees | `git.write` for mutation; `git.read` for list | worktree record, branch/base, cleanup/quarantine state |
| 9 | `core.check.run` | Run a named verification profile | `process.exec` plus workspace write tolerance | machine-readable summary, raw log reference, exit state |

Moved out of P0:

- browser navigation/control/screenshot tools — P1 verification surface;
- artifact unpacking/static reverse-engineering depth — P1/P2;
- Ghidra/REA adapters — P2;
- broad MCP server breadth — P1 after the post-P0 controlled smoke-test path;
- arbitrary terminal typing as an agent primitive — separate `terminal.input` capability and contract, not part of `process.exec`.

## Tool contracts

Static tool definitions use `schemas/tool-spec.schema.json`. Calls use `schemas/tool-envelope.schema.json`.

A representative P0 specification:

```json
{
  "schemaVersion": 1,
  "id": "core.fs.write.replace",
  "version": 1,
  "title": "Replace workspace file",
  "description": "Atomically replace a file when the caller's expected base hash matches the current file.",
  "executor": {"kind": "core", "lane": "rust-core"},
  "inputSchema": {
    "type": "object",
    "required": ["path", "content", "baseSha256"],
    "properties": {
      "path": {"type": "string"},
      "content": {"type": "string"},
      "baseSha256": {"type": "string"},
      "createParents": {"type": "boolean", "default": false}
    },
    "additionalProperties": false
  },
  "outputSchema": {
    "type": "object",
    "required": ["changed", "evidenceRef"],
    "properties": {
      "changed": {"type": "boolean"},
      "evidenceRef": {"type": "string"},
      "postSha256": {"type": "string"}
    },
    "additionalProperties": false
  },
  "capabilities": [
    {
      "id": "fs.write",
      "scope": {"paths": ["${worktree}/**"]},
      "approvalMode": "workspace"
    }
  ],
  "risk": "write",
  "sideEffects": ["workspace"],
  "approvalMode": "workspace",
  "timeoutMs": 10000,
  "cancellation": {"cancellable": true, "graceMs": 500, "partialOutput": "discarded"},
  "evidence": ["diff", "file-hash", "audit"],
  "streaming": {"supported": false, "progressEvents": false, "outputEvents": false}
}
```

Contract rules:

- `sideEffects` is always an array. `[]` means no side effect; there is no scalar `none` value.
- `approvalMode` uses the normalized enum in `docs/P0-SPEC-ADDENDUM.md` and is a request only; effective authority is the stricter of declaration and policy, omission means policy decides, and `never` is not valid.
- Capabilities are objects, never strings or nested family objects.
- Tool output embeds only small structured data. Logs/diffs/large output use evidence references.
- Errors are typed and use the canonical error codes in the envelope schema.
- Inputs are narrow. Do not add arbitrary `operation` strings to one broad filesystem/Git/process tool.

## Narrow filesystem semantics

### `core.fs.write.create`

- Fails with `conflict` if the target exists.
- Parent creation is explicit through `createParents`.
- Rejects symlink/path traversal escapes.

### `core.fs.write.replace`

- Requires `baseSha256` for existing files.
- Supports whole-file replacement in P0. Exact string replacement may be added as a narrowly schema-validated optional mode only after implementation review.
- Writes through a temporary sibling file and atomic rename where the platform supports it.
- Returns `conflict` without modifying the file when the current hash differs.

### Multi-writer arbitration

P0 uses optimistic concurrency, not hidden locking:

1. One mutable task owns one mutable worktree.
2. User edits in that worktree are respected. If they change the file hash, agent writes conflict.
3. Conflicting agent writes return typed `conflict` errors with current file evidence references.
4. Overwriting a user edit requires explicit user approval as a new operation.
5. Advisory locks may be shown in UX but expire with worker leases and are not security boundaries.
6. Path-level overlap across separate tasks is integration risk and must be surfaced to review.

## Process execution semantics

`core.process.exec` input is intentionally small:

```json
{
  "argv": ["cargo", "test", "--workspace"],
  "cwd": "${worktree}",
  "profile": "test",
  "env": {},
  "timeoutMs": 120000
}
```

Rules:

- no `shell: true`, string interpolation or implicit shell parsing in P0;
- package managers run only under named profiles such as `package-manager` and require approval because they can mutate lockfiles and access network;
- `terminal.input` is separate authority and is not granted by `process.exec`;
- every process belongs to a supervised process group;
- stdout/stderr are capped inline and preserved by evidence reference;
- cancellation sends cooperative termination, then forcefully stops the process group after a bounded grace period.

Required profiles:

| Profile | Filesystem expectation | Network expectation | Approval posture |
| --- | --- | --- | --- |
| `read-only` | no intentional workspace writes | none | session or workspace |
| `build` | build outputs inside workspace | none by default | workspace |
| `test` | test caches/artifacts inside workspace | none by default | workspace |
| `package-manager` | dependency/lockfile mutation | package registry access | explicit approval with diff evidence |
| `custom` | user-defined narrow profile | user-defined | explicit approval |

## Git/worktree semantics

- Mutable tasks receive one dedicated worktree and branch.
- `core.git.inspect` is read-only and never mutates index, refs or working tree.
- `core.git.worktree` lifecycle operations are orchestrator-mediated. Agents do not get arbitrary worktree removal authority.
- Push, commit, branch switching, patch application, force/history rewrite and destructive reset are separate P1+ tools/capabilities. They are not implied by `core.git.worktree`.
- Dirty worktrees are evidence. Cancellation does not delete them automatically.

## Check-run semantics

A named check profile contains:

- ID/display name;
- argv/cwd/environment references;
- expected artifact kinds;
- timeout, parallelism and retry policy;
- parser hints where available.

`core.check.run` returns structured status plus raw evidence. Missing evidence is never equivalent to passing. A skipped check must state why.

## Deferred inventory

| Category | P1/P2 target | Reason deferred |
| --- | --- | --- |
| Browser verification | navigate, screenshot, DOM/accessibility/network capture | needs isolated browser session and untrusted-content pipeline |
| Browser control | click/type/upload/download/authenticated profile | higher-risk control capability |
| Artifact inspection | static inventory, strings, headers, safe unpacking | needs quarantine/evidence format and analyzer adapters |
| Reverse engineering | Ghidra/REA decompile/compare/runtime evidence | integration depth is not needed for first trustworthy task loop |
| MCP breadth | multiple stdio/HTTP servers, resources/prompts | requires mature capability diffing and supply-chain controls |
| Extended filesystem | move/delete/symlink/outside-workspace writes | destructive/outside-boundary risk |
| Extended Git | commit/apply/push/rewrite | effectful and often external/history-affecting |

## MCP and CLI supply-chain controls

MCP and CLI-agent integrations are approved configurations, not ambient trust.

Required policy:

1. Imported MCP configs and workspace skills are inert until reviewed.
2. Server commands use explicit argv and cwd; package-manager indirection must pin the package/version where practical.
3. At approval time record executable path, version output, content hash when stable, server ID, transport, environment references and capability scope.
4. Revalidate on startup or first use. If the executable hash/version changes, server identity changes, or requested capabilities broaden, prior approval is invalidated.
5. If a stable hash cannot be obtained (for example a user-managed shim), the UI must label the residual supply-chain risk rather than implying verification.
6. Secrets are injected by reference only at process launch/request time.
7. MCP tools are registered as `mcp.<server>.<tool>` and pass through the same envelope/approval/audit path as built-ins.

## Supporting systems required for P0

1. Workspace inventory with ignore-aware scanning.
2. Task orchestrator with one active worker generation per task.
3. Worktree manager enforcing ownership.
4. Permission broker with persisted grants and denial explanations.
5. Evidence store using content addressing/references.
6. Audit log with hash chaining for security-relevant facts.
7. Secret broker using OS keychain/encrypted fallback.
8. Process supervisor with process groups and cancellation.
9. Provider/runtime manager using normalized stream/cost contracts.
10. Recovery reconciler for expired leases, orphaned processes, interrupted streams and unknown effects.

MCP execution, artifact quarantine and extension-host breadth are post-P0/P1. The hello-panel contract proof requires schema validation only, not a broad extension host.

## Phased implementation plan

### Phase 0: contracts only

- validate schemas/examples;
- implement schema validation utilities in Rust;
- write contract fixtures for tool envelopes, provider events, evidence refs, capability grants, approvals and usage records;
- no third-party execution.

### Phase 1: trustworthy core slice

- provider stream/cancellation/usage adapter infrastructure before extension breadth;
- task/worker/turn persistence and recovery;
- the nine P0 tools;
- audit/evidence storage;
- budget preflight and hard-cap cancellation;
- user-edit conflict behavior.

### Phase 2: reviewability and workspace workflow

- independent review flow using the review-change skill;
- named check profiles and evidence manifests;
- provider onboarding/test/repair UX;
- recovery inbox UX;
- skill review/fingerprint/invocation provenance.

### Phase 3: controlled extensibility

- declarative plugin registration;
- sandboxed hello inspector panel;
- one explicit local stdio MCP smoke-test server as a controlled post-P0 proof;
- supply-chain revalidation UX.

### Phase 4: advanced analysis and distribution

- browser verification/control;
- artifact inspection/unpacking;
- Ghidra/REA adapters;
- WASM lane;
- package signing/update/rollback;
- private plugin indexes.

## Verification strategy

Narrow checks for each increment:

- schema fixtures: valid examples pass and invalid examples produce actionable errors;
- filesystem tests for symlink escape, overwrite conflict, user-edit conflict, ignored files and binary input;
- process tests for timeout, cancellation, argv quoting and large output caps;
- Git tests in temporary repositories, including parallel worktree ownership;
- provider fixtures for interrupted stream, budget hard cap, unknown cost and subscription/quota states;
- recovery fixtures for app restart, core crash, orphaned worker and dispatched-but-unknown effect;
- MCP/CLI fixtures proving hash/version/capability changes invalidate approval;
- audit tests proving approvals, denials and evidence references are recorded;
- prompt-injection fixture proving target-derived instructions are labelled rather than followed.

## MVP risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Provider cost data differs or is unavailable | explicit `reported`/`estimated`/`unknown`/`subscription`/`quota` states, never fake precision |
| Tauri UI isolation is harder than expected | limit P0 plugin proof to narrow inspector panel contract; do not weaken main frontend trust |
| Tool scopes creep broader | keep exact P0 tool list; require schema review for additions |
| CLI runtimes cannot be fully hash-pinned | record what can be verified and display residual supply-chain risk honestly |
| Package-manager commands mutate many files | named profiles, dependency diff evidence and explicit approval |
| User edits collide with agent edits | hash-based optimistic concurrency and typed conflict recovery |
| Evidence volume grows quickly | retention settings, size caps, compression and task-scoped cleanup |
| Native CLI/provider secret leakage | minimized environment and honest residual-risk copy after secret injection |
