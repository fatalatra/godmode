# godmode implementation plan

Status: normative draft v0.2, 2026-11-26
This plan turns the architecture, UX, extensibility and provider requirements into implementation slices. The authoritative P0 contract details are in `docs/P0-SPEC-ADDENDUM.md` and `schemas/`.

## Product implementation rule

Do not confuse documentation completion with product completion. A milestone is complete only when its checks run, the app still launches or has an explicit platform blocker, and a reviewer can inspect evidence. Missing evidence is not a pass.

## Decisive sequencing correction

Provider/runtime adapter infrastructure and one trustworthy task lifecycle come **before** plugin runtime breadth, MCP breadth, model comparison, browser control and reverse-engineering depth. P0 is not “many integrations loosely connected”; it is one controlled loop that can be trusted.

P0 scope is:

- local project/task/thread/turn/worker persistence;
- normalized provider streaming, cancellation and usage/cost records;
- mock provider fixture plus Ollama/OpenRouter adapter infrastructure and one CLI-agent probe boundary;
- preflight budget rejection and hard-cap mid-stream cancellation;
- dedicated task worktree;
- the nine P0 tools listed in `docs/TOOLING-PLAN.md`;
- audit/evidence references and recovery reconciliation;
- one-primary-surface tabbed Field Console shell;
- schema-valid hello-panel manifest as a contract proof;
- reviewed/fingerprinted skill loading as data.

P0 does not include browser control, artifact unpacking/reverse-engineering depth, broad MCP, plugin marketplace/update breadth or multi-agent fan-out.

Milestone boundaries are explicit: Milestones 1–2 are the P0 vertical slice. Milestones 3–4 are post-P0 hardening and controlled contract proofs that may precede P1, but they do not widen the P0 acceptance scope. Milestones 5–6 are P1/P2 breadth.

## Milestone 0 — integrated foundation

Goal: one coherent repository baseline.

- integrate architecture, orchestration, UX, extensibility, tooling and provider references;
- integrate the initial Rust workspace/Tauri/React scaffold;
- validate every JSON schema and example in this repository;
- resolve scaffold crate names against target architecture;
- run `cargo fmt --check`, `cargo test --workspace`, frontend install/typecheck/build when the scaffold exists;
- capture exact blockers if a check cannot run.

Exit evidence: clean `main`, passing or explicitly documented checks, no unresolved merge markers, no untracked worker artifacts that should be part of the product.

## Milestone 1 — P0 contracts and provider/task vertical slice

Goal: one task can be created, streamed, cancelled, costed, persisted and recovered end-to-end using honest provider contracts.

Backend/Rust:

- implement schema validation utilities for the canonical contracts;
- persistent SQLite store with migrations and transactional domain events;
- project/thread/task/turn/worker models and state-machine enforcement;
- provider registry and normalized streaming events;
- mock provider fixture covering success, cancellation, interruption, rate limit and unknown cost;
- Ollama and OpenRouter adapter implementations or explicit credential/environment blockers;
- CLI-agent runtime probe/supervision boundary for Claude Code or Codex without claiming breadth;
- cancellation propagation to stream/runtime/task state;
- preflight budget estimate/rejection and hard-cap mid-stream cancellation;
- usage records with `reported`/`estimated`/`unknown`/`subscription`/`quota` states;
- audit log and local event subscription;
- startup reconciliation for expired leases, orphaned workers and interrupted streams;
- Tauri commands/events for the frontend.

Frontend:

- implement the Field Console shell from `docs/UX-BLUEPRINT.md` and generated tokens;
- one primary surface with tabs: Thread, Editor, Diff, Orchestration, Usage, Settings;
- projects/tasks navigator, active thread, composer, right inspector and bottom console;
- streaming/cancellation/failure/rate-limit/budget states;
- provider onboarding/add-key/test-key/repair states;
- recovery inbox states for restart/core crash/orphaned worker/interrupted stream;
- provider chip with capability/auth/cost status that never fakes precision.

Verification:

- unit tests for transitions, cancellation, budget and store recovery;
- schema fixture tests;
- mock stream fixtures;
- frontend typecheck/build;
- manual or automated screenshot of the shell.

## Milestone 2 — P0 workspace execution surfaces

Goal: tasks have useful evidence and isolation.

- Git repository detection and dedicated worktree lifecycle;
- checkpoint before mutation;
- file tree in navigator and editor main tab;
- narrow brokered tools: filesystem read/create/replace/list, search, process exec, Git inspect/worktree, check run;
- user-edit conflict detection through expected hashes;
- process-group supervision and cancellation;
- diff viewer using real Git diff data;
- named check runner for tests/lint/typecheck/build;
- evidence references linking diff/logs/check output/cost/risk.

Verification:

- temporary Git repository tests;
- symlink/path traversal and conflict tests;
- process timeout/cancellation/output-cap tests;
- evidence manifests for successful and failed checks.

## Milestone 3 — post-P0 hardening: review, security and memory loop

Goal: godmode actively protects the owner from naive agent output.

- independent reviewer context for completed implementation tasks;
- review-change skill execution with fingerprint/provenance recorded;
- security review pass for high-risk changes;
- missing-evidence states and review waivers with audit;
- attention/review inbox;
- project memory/decision journal;
- context capsule for model/provider handoff;
- failed-approach memory to prevent prompt spirals;
- architecture contract checks.

## Milestone 4 — post-P0 controlled extensibility proof

Goal: first real extension surfaces without broad unsafe runtime scope.

- manifest loader/validator for `plugin.json` using the canonical schema;
- declarative contribution registry;
- hello inspector panel rendering in an isolated local-dev surface;
- skill loader trust states and manual invocation;
- one explicit local stdio MCP smoke-test configuration with executable/version/hash revalidation;
- capability diff approval and audit evidence;
- clear disabled/P1 surfaces for browser/artifact/reverse-engineering integrations.

## Milestone 5 — P1 verification and advanced workspace surfaces

Goal: expand only after the trustworthy loop is stable.

- browser verification evidence: navigation, screenshot, DOM/accessibility snapshot, console/network metadata;
- browser control as separately approved high-risk capability;
- artifact inventory/static inspection and quarantine;
- richer MCP lifecycle and health dashboard;
- model comparison metrics;
- split main surface layouts;
- plugin packaging/update/rollback alpha.

## Milestone 6 — P2 product breadth and polish loop

Goal: make the product broader and polished without weakening trust.

- Ghidra/REA/reverse-engineering adapters;
- WASM plugin lane;
- package signing/private indexes/marketplace research;
- multi-agent planner fan-out after single-task lifecycle reliability is proven;
- screenshot-driven UI review in dark and light themes;
- keyboard map implementation pass;
- responsive resize/collapse behavior;
- performance pass: startup, panel switching, scrolling, streaming rendering;
- bugfix loop: triage, fix, verify, repeat.

## Parallelization guidance

After Milestone 0, workers can be parallel when their file ownership is disjoint:

- backend/store/orchestration worker: `crates/core`, `crates/store`, `crates/orchestrator`, migrations;
- provider worker: `crates/providers`, provider fixtures/catalog;
- runtime/git worker: `crates/runtime`, `crates/git`, process/worktree tests;
- frontend worker: `apps/web` and design token mapping;
- Tauri integration worker: `src-tauri` bridge only after backend contracts stabilize.

Shared contract changes must be coordinated explicitly. Do not let parallel workers silently redefine task states, provider event schemas, capability semantics or cost units.
