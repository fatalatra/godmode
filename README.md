# godmode

godmode is a local-first AI coding control plane and workbench: fast Rust core, direct-to-provider streaming, isolated agent tasks, reviewable diffs, transparent model cost, and extensible tools/plugins/skills.

The product is inspired by the interaction quality of modern agent workspaces, but it is an independent implementation with its own architecture, code, brand and visual identity.

## Current scaffold

This checkout contains the first compile-tested implementation skeleton:

- `crates/types` — canonical shared wire/domain contracts, IDs, events, capabilities, provider streams, usage, evidence and redaction types.
- `crates/core` — project/task/thread/turn domain composition, canonical state machines, audit-hash helpers and cancellation handles.
- `crates/store` — initial SQLite persistence boundary for projects, tasks and domain event rows.
- `crates/providers` — provider trait, model descriptors, registry and deterministic mock streaming provider.
- `crates/cost` — token usage, latency-aware usage metering and micro-USD cost calculation for two sample models.
- `crates/runtime` — cancellation-aware turn runtime over the provider registry.
- `crates/git` — task-scoped worktree/branch planning boundary.
- `crates/memory` — durable memory/recall/compaction boundary seat.
- `crates/indexer` — ignore-aware local file indexing primitives.
- `src-tauri` — Tauri 2 desktop shell with an initial bootstrap command.
- `apps/web` — React + TypeScript static workbench shell with task rail, thread, inspector, model/provider bar and cost/latency meter.

No real provider API calls are implemented yet. Provider behavior is represented by traits, types and a mock streaming implementation.

## Requirements

- Rust stable via Cargo (`cargo` on the initial build machine)
- Node.js and npm
- Tauri platform prerequisites already provided by the desktop operating system

Do not commit `.env` files, provider credentials or API keys.

## Setup

```sh
npm install
```

## Run checks

```sh
cargo fmt --check
cargo test --workspace
npm run typecheck:web
npm run build:web
```

If `cargo` is on `PATH`, the shorter `cargo fmt --check` and `cargo test --workspace` commands are equivalent.

## Run the web workbench

```sh
npm run dev:web
```

Vite serves the workbench at `http://localhost:5173`.

## Run the desktop shell

```sh
npm run tauri dev
```

The Tauri configuration builds/serves `apps/web` and opens the desktop window. The first shell command is `bootstrap_state`, which exposes mock model descriptors, sample pricing and task statuses to the frontend bridge.

## Implementation direction

- Keep Rust responsible for orchestration, provider streaming, cost metering, indexing, persistence, process control and Git operations.
- Keep React/TypeScript responsible for dense interactive workspace surfaces.
- Keep data local by default; SQLite is the first persistence target.
- Preserve cancellation as a first-class part of every streaming turn.
- Add provider implementations behind `ModelProvider` rather than hard-coding vendor behavior into the runtime.
- Add product decisions to `docs/DECISIONS.md` when they affect direction.
