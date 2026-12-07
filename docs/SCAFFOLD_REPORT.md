# Initial implementation scaffold report

## Files and areas changed

- Root workspace: `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, expanded `README.md`.
- Rust crates:
  - `crates/core`: project/task/thread/turn/agent-run domain models, typed IDs, explicit task state machine, domain/audit events.
  - `crates/providers`: provider trait, model descriptors, registry, completion streaming types, deterministic mock provider, cancellation tests.
  - `crates/cost`: token/latency usage meter, micro-USD cost calculation, sample pricing for `gpt-4o-mini` and `claude-3.5-sonnet`.
  - `crates/runtime`: cancellation-aware `TurnRuntime` over the provider registry.
  - `crates/gitx`: task-scoped branch/worktree path planning and slug validation.
  - `crates/memory`: bundled-SQLite schema and minimal project/task/event persistence boundary through `rusqlite`.
  - `crates/indexer`: ignore-aware file scanning and file classification primitives.
- Tauri shell: `src-tauri/Cargo.toml`, `build.rs`, `src/main.rs`, `tauri.conf.json`, `capabilities/default.json`, generated original PNG icons.
- React frontend: `apps/web` with Vite/TypeScript configuration and original dark workbench UI (`TaskRail`, `ThreadView`, `Inspector`, `TopBar`, static data and styling).
- Product records: `docs/DECISIONS.md` and this report.

## Verification evidence

- `cargo fmt --all -- --check`: passed.
- `cargo test --workspace`: passed; 18 focused unit tests passed across core state transitions, cost calculation, git planning, indexing, memory persistence/events, provider registry/streaming/cancellation, and runtime streaming/cancellation. The Tauri shell also compiled as a workspace test target.
- `cargo clippy --workspace -- -D warnings`: passed.
- `npm install`: passed and produced `package-lock.json`.
- `npm audit`: final result `found 0 vulnerabilities`. The first Vite 5 pin reported the known esbuild development-server advisory, so the scaffold was moved to the older-but-current stable Vite 7 line (`7.3.7`) rather than the newest Vite 8 line.
- `npm run typecheck:web`: passed (`tsc --noEmit`).
- `npm run build:web`: passed; Vite 7.3.7 transformed 32 modules and emitted `dist/index.html`, CSS and JS bundles.
- `npm run tauri -- info`: completed successfully; it recognized Rust 1.100.0, Node 24.16.0, `tauri` 2.12.5, `tauri-build` 2.7.4, `frontendDist` at `../apps/web/dist`, and the dev URL. It reports patch-level newer upstream Tauri releases; the scaffold intentionally uses slightly older exact pins rather than brand-new releases.
- The Vite workbench was opened in Orca's embedded browser at 1449x966 and visually checked: task rail, central thread, inspector tabs, provider/model bar, cost/latency meter, streaming state and composer rendered cohesively.

## What is real versus stubbed

Real and compile-tested:

- Rust workspace compiles, including the Tauri shell.
- Task transitions are explicit and reject invalid transitions without mutating state.
- Provider registry rejects duplicate IDs and finds provider/model descriptors.
- Mock provider streams chunks, usage and finish events through Tokio channels.
- Streaming turns expose a cancellation token and terminate with a cancelled finish reason in tests.
- Cost calculation produces deterministic micro-USD input/output/total values for two sample models.
- SQLite memory store migrates schema and persists projects, tasks and serialized event audit rows.
- Indexer scans a local tree while respecting ignore rules and size limits.
- Frontend typechecks and builds; the workbench is polished but static.

Still stubbed or deferred:

- No real provider network calls, authentication, retries, rate limiting or persistent connections.
- Frontend does not yet invoke the Tauri `bootstrap_state` command; all visible workbench data is static sample data.
- File tree, diff viewer and terminal panel are visual placeholders, not live workspace integrations.
- `gitx` plans branch/worktree names but does not create or manage real Git worktrees yet.
- Memory persistence is intentionally minimal and is not yet a full repository/query layer for turns, runs, artifacts or checkpoints.
- Indexer classifies files but does not hash, chunk, parse symbols or maintain incremental state.
- Cost catalog is static sample pricing for ordinary input/output tokens; cache token pricing and provider price refresh are not implemented.
- Plugin, skill, MCP, reverse-engineering integration and permission manifests are not implemented yet.

## Next implementation steps

1. Wire the React shell to `bootstrap_state` and add Tauri commands/events for task snapshots, streamed turn events and cancellation.
2. Implement real OpenRouter and Ollama providers behind `ModelProvider`, with user-controlled credential injection and direct streaming.
3. Persist turns, agent runs, usage/cost quotes and audit events in SQLite behind a clearer repository interface.
4. Implement real Git worktree creation/status cleanup in `gitx`, then surface live file and diff state in the inspector.
5. Add process/terminal execution boundaries in `runtime` and connect them to the terminal placeholder.
6. Add an extensibility manifest format plus one sample local tool/plugin/skill.
7. Expand indexing into incremental content indexing and tree-sitter-aware symbol extraction.
