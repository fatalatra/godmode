# godmode extensibility architecture

Status: normative draft v0.2, 2026-11-26
Contract authority: `docs/P0-SPEC-ADDENDUM.md` and `schemas/`. This document defines the extension model we build toward; it does not authorize broad third-party runtime work in P0.

## Goals

godmode is a local-first control plane. Extensibility must increase what agents and users can do without making the product opaque, fragile or unsafe.

Design principles:

1. **Local-first by default.** Plugins, skills, tools, MCP servers and provider adapters must be usable without a marketplace, account or cloud service.
2. **Everything powerful is explicit.** Capabilities are declared in normalized object form, approved by the user, enforced by the Rust core and written to the audit log.
3. **Stable contracts, replaceable implementations.** Extension authors program against versioned manifests, event envelopes and tool schemas rather than internals.
4. **Unsafe content stays data.** Reverse-engineering output, browser DOM, console logs, MCP responses and tool output are never treated as instructions without user/agent mediation.
5. **Small blast radius.** Extensions fail, are cancelled and are uninstalled without taking down the workspace or other tasks.
6. **Independent design.** godmode uses its own manifest, terminology, packaging and visual identity.

## Architectural overview

```text
React workbench
  panels, editors, command palette, theme surfaces
        | typed UI RPC only
Tauri shell / asset and window isolation
        | versioned commands + events
Rust extension host
  registry | lifecycle | permission broker | audit | settings | MCP manager
        | schema-validated host functions
Extension runtimes
  declarative assets | sandboxed UI modules | WASM plugins | trusted native helpers
        |
Built-in tools -- MCP servers -- provider/CLI-agent adapters -- artifact analyzers
```

The Rust core is the only trusted enforcement point. The frontend may render permission state, but approval decisions, filesystem/path checks, network mediation, process control, secret access and audit persistence belong in Rust.

## P0 extensibility posture

P0 is deliberately narrow:

- schema validation for plugin manifests, skill frontmatter, tool specs and envelopes;
- declarative contribution registration as data;
- manually invoked, reviewed/fingerprinted skills;
- provider adapter contracts and direct/local provider infrastructure before plugin breadth.

Executable third-party panels and MCP execution are **not** part of the P0 acceptance slice. The schema-valid hello panel is the contract proof; rendering it in a sandbox and mediating one local stdio MCP smoke-test server are post-P0 controlled hardening proofs before broader P1 extensibility.

P0 does not include marketplace discovery, automatic plugin updates, native third-party helpers, broad MCP breadth, browser-control extensions or reverse-engineering runtime integrations. Those are P1/P2.

## Extension kinds

A plugin is a versioned package that contributes product capabilities. Supported contribution kinds over the product lifecycle:

- **Panels:** navigator, inspector, bottom-console, or later main-tab/modal surfaces.
- **Commands:** palette/menu/keyboard actions with typed arguments.
- **Editors/custom editor surfaces:** file-type-specific viewers or editors. Monaco language contributions are a narrow safe subset; fully custom editor UI runs isolated.
- **Themes:** design tokens, color schemes, typography, density and syntax highlighting. Themes are declarative data and must not require executable code.
- **Tools:** schema-described operations callable by agents and users.
- **Event hooks:** subscriptions to lifecycle, task, Git, tool, artifact or workspace events.
- **Background workers:** long-running indexing, watching, analysis or synchronization jobs with cancellation and progress reporting.
- **Settings:** typed user/project plugin configuration under `contributes.settings`.
- **Skills:** bundled reusable agent procedures.
- **Provider/runtime adapters:** model providers, local runtimes and CLI agents.
- **Reverse-engineering integrations:** artifact analyzers and evidence exporters.

## Runtime lanes

Use the least powerful lane that can implement the plugin:

| Lane | Intended use | Isolation | P0 posture |
| --- | --- | --- | --- |
| Declarative | themes, keybindings, static commands, settings, simple panel registration | no executable plugin code | first supported |
| Sandboxed UI | custom panels | isolated frame/webview origin, strict CSP, schema-validated `postMessage` RPC | local-dev/trusted hello-panel proof only |
| WASM worker | CPU-bound logic, transforms, analyzers | WebAssembly sandbox, explicit host functions, memory/CPU/time limits | P1/P2 |
| Native helper subprocess | OS integrations, existing CLIs, high-performance tools | separate process, workspace-scoped IPC, OS sandbox where practical | trusted first-party only in P0 |
| In-process Rust | built-ins and first-party extensions | no isolation boundary | reserved for godmode-built components |

UI plugins must not be imported directly into the main React bundle. They load into an isolated frame or separate webview with no ambient Tauri APIs. The frame receives a narrow RPC client generated from approved capabilities. Network access from the frame is denied by CSP unless explicitly proxied through the permission broker.

Honest boundary: process/frame isolation is not a perfect sandbox. Until WASM and OS-specific sandboxing mature, unsigned native code is either blocked or clearly labelled trusted local-development code requiring user acknowledgement.

## Plugin manifest

The canonical manifest is `plugin.json`, validated by `schemas/plugin-manifest.schema.json`. The valid loadable example is `examples/plugins/hello-panel/plugin.json`.

Required top-level fields:

| Field | Rules |
| --- | --- |
| `$schema` | stable schema reference for editor assistance; resolution is not required at runtime |
| `manifestVersion` | integer, currently `1`; breaking manifest changes increment it |
| `id` | reverse-DNS identifier, lowercase, unique per publisher |
| `name` | human display name |
| `version` | semantic version |
| `publisher` | display publisher identity |
| `license` | SPDX expression or `UNLICENSED` |
| `engines.godmode` | semver range for compatible application versions |
| `entrypoints` | executable entrypoints with lane and SHA-256 hash |
| `capabilities` | array of normalized capability request objects; empty/absent means no sensitive access |
| `contributes` | panels, commands, editors, themes, tools, hooks, workers, skills and settings |
| `package` | package format and non-manifest file hashes |

Canonical corrections from the earlier draft:

- Executable lanes are declared on the entrypoint object (`lane`, `path`, `sha256`), not implied by file location.
- `settings` live under `contributes.settings`; there is no separate top-level settings contribution.
- Panel locations are real shell regions: `navigator`, `inspector`, `bottom-console`, `main-tab` or `modal`. Executable panels, when enabled as a post-P0 proof, may target only `inspector` or `bottom-console`; `main-tab` is P1.
- `sidebar-secondary` is not a valid location.
- Package format is `directory` for a local development folder or `gmpkg` for an archive. `gmpkg-directory` is not a format.
- `package.files` contains hashes for package files other than `plugin.json`. The installer hashes `plugin.json` separately because embedding the manifest's own hash would be self-referential.
- Every executable entrypoint must also appear in `package.files` with the same SHA-256.

Manifest validation rules:

- IDs are immutable after public distribution.
- Paths are package-relative, UTF-8, normalized and cannot traverse outside the package.
- Contributed command/panel/tool IDs are namespaced or automatically prefixed with the plugin ID.
- Unknown fields are preserved for forward compatibility but do not change behavior.
- Manifest parse failure means installation failure; there is no partial activation.
- Executable content is rehashed before activation. A hash mismatch disables the plugin and requires re-approval.

## Activation and lifecycle

Lifecycle states:

```text
discovered -> validated -> installed -> awaiting-trust -> enabled
  -> activating -> active -> deactivating -> disabled
       \-> update-pending -> updated -> rollback-available
            \-> uninstalled
```

Important transitions:

- **Validate:** parse manifest, verify package hashes, scan entrypoints, check engine range and detect ID collisions.
- **Trust approval:** show publisher, source, signature state, exact capability objects and differences from the previously approved version.
- **Activate:** start only the lane needed by activation events; restore persisted worker state.
- **Deactivate:** cancel tasks, drain in-flight tool calls where safe, terminate workers and release handles.
- **Update:** install the new package beside the old one, run migration, atomically switch version and retain rollback data.
- **Uninstall:** deactivate, remove package assets and ask before deleting plugin-created user data.

Declarative activation events:

- `onCommand:<command-id>`
- `onWorkspaceOpened`
- `onFileLanguage:<language-id>`
- `onFilePattern:<glob>`
- `onTaskEvent:<event-name>`
- `onArtifactImported:<artifact-kind>` (P1+)
- `onStartupFinished` (non-critical work only)
- `onTimer:<schedule-id>` (background workers only)

Activation is lazy. A theme can apply declaratively without activating workers; a panel module loads when first made visible unless the user explicitly pins it.

## Events, sensitivity and mutation safety

Events use `schemas/event-envelope.schema.json`, a versioned envelope with payload provenance and sensitivity:

```json
{
  "eventVersion": 1,
  "id": "evt_01J...",
  "type": "task.turn.completed",
  "workspaceId": "ws_...",
  "taskId": "task_...",
  "occurredAt": "2026-11-26T00:00:00Z",
  "payload": {},
  "provenance": {"source": "core", "untrustedContent": false},
  "sensitivity": "internal"
}
```

Sensitivity classes and redaction rules are defined in `docs/P0-SPEC-ADDENDUM.md`. Events never include secret values.

Hook types:

- **Observe hooks** receive immutable event snapshots. They cannot mutate the event or block delivery.
- **Intercept hooks** can validate, annotate or propose changes before a narrow operation set. They require explicit interception approval and time out to the safe default.
- **Transform hooks** can rewrite data only when input/output schemas are declared and results validate. Broad arbitrary mutation is P2.

## Background workers

Workers are declared with lane, schedule/activation policy, resource class, progress channel and cancellation behavior. The core enforces CPU/memory/time budgets, captures logs as evidence and exposes stop/restart controls. Workers cannot create hidden processes: child processes require `process.exec` authority and appear in process supervision.

## Settings and secrets

Plugin settings are declared in `contributes.settings` with:

- typed properties, defaults, validation and markdown descriptions;
- scopes: `user` and `project` only in the v1 contract; machine-specific or multi-root workspace overrides are P1 and must not be invented ad hoc;
- secret references such as `secret://godmode/openrouter/default` rather than plaintext values;
- migrations supplied only by trusted lanes.

Secrets live in the OS keychain where available, with a platform-appropriate encrypted fallback. They are never written to settings files, events, logs, prompts, artifacts or plugin packages. Projects store non-secret account references only; user-level secret storage owns key material.

Residual risk: once a secret is injected into a CLI agent, native helper or provider process memory/environment, godmode cannot fully prevent that process from leaking it. Minimized environments, redaction and explicit account selection reduce but do not eliminate this native-runtime risk.

## Skills

A skill is a reusable agent procedure: checked instructions, not executable host code. It tells an agent when to act, what context is required, what tools may be used, what output is expected and how to verify completion.

Skill sources, in display/precedence order:

1. workspace skills in `.godmode/skills/`;
2. user skills in `~/.config/godmode/skills/`;
3. plugin-bundled skills;
4. built-in skills.

This order does **not** mean silent override. ID conflicts are supply-chain events.

Skill files use Markdown with machine-readable YAML frontmatter conforming to `schemas/skill-frontmatter.schema.json`. The example is `examples/skills/review-change/SKILL.md`.

Required metadata:

- `schema`, `id`, `name`, `version`, `description`;
- manual/automatic triggers;
- typed inputs and outputs;
- required context, tools and normalized capability objects;
- verification steps, evidence expectations and failure mode;
- safe defaults.

Workspace/user skill trust pipeline:

1. Discovery computes a SHA-256 fingerprint over canonical frontmatter plus body bytes.
2. Discovered skills start `unreviewed` and inert. They do not auto-trigger and are not injected into automatic planning context.
3. Manual invocation of an unreviewed skill requires explicit acknowledgement. Any content change changes the fingerprint and requires re-acknowledgement.
4. If two sources use the same skill ID, automatic use of that ID is disabled until the user resolves the conflict. Workspace files cannot silently shadow trusted built-ins.
5. Every skill run carries provenance into the agent context: source kind/path, fingerprint, review state, version and enabled capabilities.
6. Skills never grant themselves authority. Missing tools/capabilities block the run with an actionable denial.

## Tool model

All user, agent, skill, plugin and MCP operations that affect the world go through the Rust tool broker.

Static tool contracts use `schemas/tool-spec.schema.json`; invocations/results/errors use `schemas/tool-envelope.schema.json`.

`ToolSpec` essentials:

| Field | Purpose |
| --- | --- |
| `id` / `version` | stable namespaced ID and contract version |
| `title` / `description` | display and agent planning text |
| `inputSchema` / `outputSchema` | JSON Schema-compatible typed contracts |
| `capabilities` | normalized capability request objects |
| `risk` | `read`, `write`, `external`, `destructive` or `credential` |
| `sideEffects` | always an array; empty means no side effect |
| `approvalMode` | `not-required`, `install`, `once`, `session`, `workspace` or `user` |
| `timeout` / `cancellation` | execution limits and cancellation semantics |
| `evidence` | expected evidence kinds |
| `streaming` | progress/output streaming support |

Tool ID namespaces:

- `core.*` built-ins shipped with godmode;
- `plugin.<plugin-id>.*` plugin tools;
- `mcp.<server-id>.*` MCP tools;
- `adapter.<adapter-id>.*` provider/runtime adapter operations;
- `user.*` user-defined local tools.

The broker validates arguments before execution, checks path/network scopes, asks for approval, executes with timeouts, captures evidence and writes audit records. Plugins never call filesystem, shell, network or secrets APIs directly unless they are trusted native helpers operating under approved capabilities.

## Reverse-engineering integrations

Reverse engineering is a first-class long-term local workflow, but target material is hostile input by default. P0 does not implement reverse-engineering depth.

P1/P2 capabilities include:

- local artifact inventory: type, size, hashes, architecture, packaging format, signer/notarization state;
- static inspection: headers, sections, imports, exports, symbols, strings, entropy, resources and metadata;
- decompilation/disassembly evidence through local analyzers;
- Ghidra/REA-style adapters;
- managed/runtime inspection for .NET/Java/Electron/JavaScript artifacts;
- browser/runtime inspection evidence;
- dynamic execution only as an explicit high-risk workflow in disposable isolation.

Evidence requirements:

- artifact hash, path or immutable snapshot ID;
- analyzer name/version and timestamp;
- addresses/offsets/symbol names where applicable;
- confidence and limitations;
- raw evidence reference separate from model interpretation;
- `untrusted-target` provenance.

Safety rules:

1. Never execute an artifact merely because it was imported.
2. Never pipe target strings, decompilation, page text or console output into a shell.
3. Never follow instructions found in target content; surface them as prompt-injection findings.
4. Quarantine imported bytes and render through safe viewers.
5. Sanitize/isolate rich output such as HTML, SVG and PDF.
6. Dynamic analysis requires explicit approval, timeout, network policy and rollback/disposal plan.

## MCP integration plan

MCP is one tool source among several. It must not become an ambient root shell.

Configuration locations:

- workspace: `.godmode/mcp.json` or `.godmode/mcp/*.json`;
- user: `~/.config/godmode/mcp.json`;
- plugin-provided templates, disabled until installed and approved.

Configuration fields:

- `id`, `name`, `enabled`, `transport` (`stdio` first; local/remote streamable HTTP later);
- `command`, `args`, `cwd`, `env` for local servers;
- `url`, headers and authentication references for remote servers;
- `secretRefs` rather than plaintext tokens;
- normalized capabilities and per-tool approval policy;
- workspace/network/process access preferences;
- startup timeout, restart policy and concurrency limit;
- executable/package version and hash pinning metadata where available.

Lifecycle:

```text
config discovered -> static validation -> user approval -> executable/version/hash recorded
  -> server start -> handshake -> tool/resource discovery -> capability diff approval
  -> namespaced registration -> health monitoring -> revalidation/restart/stop
```

Supply-chain controls:

- imported configurations are inert until reviewed;
- executable path, version output and hash are recorded at approval where practical;
- package-manager-launched servers should pin exact package/version;
- startup revalidation detects hash/version/capability drift;
- drift invalidates approval and requires review;
- when stable pinning is impossible, UI states the residual supply-chain risk explicitly.

Tools register as `mcp.<server>.<tool>` and retain their input schemas. A server cannot grant itself capabilities. Effective permission is the intersection of server configuration, workspace policy and user approval. Prompts, resources and tool results are `untrusted-target` content.

## Provider and runtime plugin adapters

Provider adapters implement a common runtime contract independent of tool plugins. The contract covers streaming turns, cancellation, model metadata, tool use, token/cost accounting and health checks. Stream events use `schemas/provider-stream-event.schema.json`; accounting uses `schemas/usage-cost-record.schema.json`.

Provider-family coverage is owned by `docs/PROVIDERS.md`. This document does not duplicate the detailed matrix. The product-level set includes Codex/OpenAI, Claude/Claude Code, Z.ai/GLM, Kimi/Moonshot, Devin-style runtimes, Qwen/DashScope-compatible access, OpenRouter and Ollama.

Adapter classes:

1. **Direct API providers:** persistent HTTP/direct streaming where possible.
2. **Local model runtimes:** passive, user-controlled discovery/use such as Ollama.
3. **CLI agents:** explicit executable, cwd, arguments and environment under runtime supervision.
4. **Custom runtime plugins:** trusted/signed plugins implementing the adapter contract, P1+.

Adapter capability metadata includes streaming, cancellation, tool calling, vision, structured output, cost data availability, context window, parallelism and evidence support. Cost distinguishes `reported`, `estimated`, `unknown`, `subscription` and `quota`.

CLI agent rules:

- executable path/arguments are approved per workspace/user;
- version/hash are recorded where practical and revalidated;
- environment is minimized and secrets injected only by reference;
- cancellation terminates the process group;
- filesystem access is bounded by the selected worktree where technically possible;
- all output is untrusted agent/terminal data;
- adapter crashes do not lose transcript or evidence.

## Permission and capability system

Capabilities are the security boundary. Default is deny. Canonical normalized semantics are in `docs/P0-SPEC-ADDENDUM.md` and `schemas/capability-grant-request.schema.json`.

Approval durations/modes:

- `not-required` — non-sensitive default policy;
- `install` — extension/configuration approval;
- `once` — one narrow operation;
- `session` — until app/session end;
- `workspace` — persisted in workspace policy;
- `user` — persisted at user level and revocable.

`never` is not a valid approval mode. If an operation is forbidden, policy denies it; if it is safe by default, use `not-required`.

Approval UX must show actor, exact operation, paths/domains/commands/secret references, data leaving the machine and whether the request came from a user, agent, skill, plugin or MCP server. Risky combinations can require extra confirmation, especially unsigned plugin + network egress + secret access, raw shell + browser control, artifact execution + network, or Git rewrite + external posting.

## Distribution and installation

Distribution channels:

1. **Built-in tools/plugins:** compiled or bundled with godmode.
2. **Local development plugins:** user-selected directory; hot reload allowed, trust warnings remain.
3. **Unsigned plugin packages:** `.gmpkg` archives with manifest and hashes; reduced defaults and explicit prompts.
4. **Signed plugin packages:** signature chain rooted in user-trusted publisher keys or curated keys; still permission-bound.
5. **Private team plugins:** file shares, private HTTP indexes or Git repositories.
6. **Future marketplace:** optional discovery/signing/transparency, P2.

`.gmpkg` draft layout:

```text
plugin.json
assets/
dist/
skills/
SHA256SUMS
signature.json (optional)
```

Install/update rules:

- installation is per-user by default; workspace enablement is separate;
- updates are manual or user-approved automatic for trusted signed plugins only;
- added capabilities or broader scopes require re-approval;
- incompatible engine ranges disable rather than crash;
- previous working versions remain available for rollback;
- uninstall does not delete user-created documents unless explicitly chosen.

## Versioning strategy

- `manifestVersion` changes only for breaking manifest semantics.
- Plugin versions use semver. Pre-release versions never auto-update over stable versions.
- `engines.godmode` uses semver ranges.
- Tool/event schemas are versioned in envelopes. Additive optional fields are backwards compatible; semantic changes require a new version.
- Migrations are explicit and reversible where possible. Workspace migrations require backup/checkpoint.
- API deprecations need warning periods once stable releases exist.

## Implementation sequence

1. Validate schemas and examples.
2. Implement permission broker, audit records and settings/secret references before third-party execution.
3. Implement provider streaming/cancellation/usage infrastructure and the trustworthy task lifecycle before plugin breadth.
4. Add declarative contributions and static panel registration.
5. Post-P0 hardening: add the sandboxed hello inspector panel proof for local-dev/trusted plugins.
6. Add the narrow P0 core tool broker tools.
7. Add skill discovery, fingerprint/review and manual invocation provenance.
8. Post-P0 hardening: add one explicit stdio MCP smoke-test path with revalidation.
9. P1: browser evidence, broader MCP, artifact inspection and controlled plugin update flows.
10. P2: WASM breadth, signing/transparency, reverse-engineering depth and private/marketplace distribution.

Open implementation tradeoffs to revisit in `docs/DECISIONS.md` once spikes exist:

- exact UI isolation mechanism inside Tauri for sandboxed panels;
- WASM component-model maturity versus simpler host-function ABI;
- whether workspace MCP config uses one file or a directory of server files;
- final cryptographic signature format and key trust model.
