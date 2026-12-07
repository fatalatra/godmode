# P0 Tauri composition report

## Implemented vertical slice

The checkout now has a store-backed composition root in `godmode-app`, a thin Tauri command/event bridge, and a typed React facade adapter. The demonstrable path is: open/create a local project, create a task/thread, provision a non-destructive Git worktree, persist the prompt as redacted evidence, run a mock-provider turn, journal normalized stream events, persist usage/cost truth, capture worktree status/patch evidence, cancel a live stream end-to-end, and reopen the SQLite database with startup reconciliation instead of silently resuming ownership.

The first provider proof is explicitly the offline mock fixture. No live-provider success is claimed and no secrets or credentials are used.

## Exact files changed

- `Cargo.toml`, `Cargo.lock`
- `package-lock.json`
- `apps/web/package.json`
- `apps/web/src/components/MainSurface.tsx`
- `apps/web/src/components/Navigator.tsx`
- `apps/web/src/components/ThreadSurface.tsx`
- `apps/web/src/data/tauriWorkbenchFacade.ts` (new)
- `apps/web/src/hooks/useWorkbench.ts`
- `crates/api/Cargo.toml`, `crates/api/src/lib.rs`
- `crates/app/Cargo.toml`, `crates/app/src/lib.rs`
- `crates/app/tests/vertical_slice.rs` (new)
- `crates/core/src/evidence_store.rs` (new), `crates/core/src/lib.rs`
- `crates/git/src/evidence.rs`
- `crates/orchestrator/src/lib.rs`
- `crates/runtime/src/evidence.rs`
- `crates/store/src/store.rs`
- `docs/DECISIONS.md`
- `src-tauri/Cargo.toml`, `src-tauri/src/main.rs`, `src-tauri/tauri.conf.json`

## Command/event surface

Implemented Tauri commands:

- `bootstrap_state`
- `open_project`
- `create_task`
- `start_turn`
- `cancel_turn`
- `get_project_snapshot`
- `get_task_snapshot`
- `list_events`
- `list_usage`
- `list_task_evidence`
- `inspect_task_worktree`
- `read_evidence_text`
- `startup_recovery`

Canonical domain events are emitted on the Tauri topic `godmode-domain-event` as versioned `EventEnvelope` values. Provider output remains journal-backed normalized provider-stream payloads rather than ad hoc UI events.

## Proven scenarios

`cargo test -p godmode-app --test vertical_slice` proves:

1. `create_run_persist_evidence_and_reopen_recovers`
   - initializes a real temporary Git repository;
   - creates project/thread/task;
   - provisions a canonical task worktree;
   - writes one test file during the mock stream;
   - completes the mock turn;
   - persists usage with priced mock-catalog cost metadata;
   - persists redacted patch and diagnostic evidence with `artifact://` references;
   - reads status/diff inspection truthfully;
   - verifies monotonic domain journal ordering;
   - drops/reopens the app and records lost-worker recovery instead of fabricating liveness.
2. `user_cancel_reaches_mock_stream_and_terminal_durable_state`
   - starts a mock stream, requests user cancellation, reaches the live cancellation token/provider loop, and finishes in durable `cancelled` state with a durable cancellation-request event.
3. `interrupted_mock_stream_is_failed_not_completed`
   - interrupted provider output becomes durable `failed`, not completed.

Existing orchestrator/store/provider tests additionally cover budget-hard-cap cancellation, malformed/rate-limited streams, unknown/subscription/quota cost states, idempotent usage writes, audit-chain verification, one-writer behavior and startup reconciliation.

## Contract-proposal dispositions

Recorded in ADR-026:

1. Child cancellation reason cascade: deferred; P0 has direct turn cancellation only and no child execution cascade.
2. Provider-authoritative remote zero-cost representation: deferred post-P0.
3. Cross-provider token arithmetic pinning: deferred pending coordinated contract work.
4. Cache/TTL-aware pricing: deferred post-P0.
5. Pausable/continuable finish reason: deferred.
6. Structured tool/thinking request representation: deferred.
7. Duplicate evidence stores: accepted and fixed; `godmode-core::LocalEvidenceStore` is the single implementation, with Git/runtime compatibility facades supplying provenance.
8. Evidence retention: accepted as a finite 30-day P0 default rather than uncapped retention.

## Checks run

All completed successfully in this checkout:

```sh
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace -- -D warnings
npm run typecheck:web
npm run test:web
npm run build:web
```

The final full Rust run reported every suite passing (including 3/3 composition vertical-slice tests). The final web run reported 10/10 tests passing and a successful Vite production build. `git diff --check` also passes.

## Reproduce the vertical slice

Automated proof:

```sh
cargo test -p godmode-app --test vertical_slice -- --nocapture
```

Full verification:

```sh
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace -- -D warnings
npm run typecheck:web
npm run test:web
npm run build:web
```

Interactive shell proof from the repository root:

```sh
export GODMODE_DB_PATH="$HOME/.godmode/godmode.db"
export GODMODE_EVIDENCE_ROOT="$HOME/.godmode/evidence"
npm run tauri dev
```

Then create a task from the task empty state, type a composer prompt, send it, observe mock-labelled streaming/evidence/usage state, use cancel during a stream, and restart the shell to inspect recovery. The project root defaults to the process current directory; run the command from a Git repository for worktree provisioning.

## Remaining alpha gaps

- The React adapter is intentionally minimal vertical-slice glue, not full product parity: checks, terminals, browser control, rich file contents, review actions, worker restart and multi-agent orchestration remain fixture/P1 surfaces or absent.
- Only the mock provider is wired into the default registry. Ollama/OpenAI/Anthropic adapters exist in `crates/providers` but are not configured as live optional accounts in this shell.
- No real secret storage or provider-account onboarding is wired; CSP is now non-null/restrictive, but live credentials must remain out until that path is designed and verified.
- Git evidence capture proves status/diff persistence but does not implement destructive cleanup, merge delivery, review gates or check execution.
- Startup recovery is honest but conservative: active workers become lost/recovery findings after restart; there is no live-process reattach proof yet.
- The UI creates tasks with a generated title/instruction template because the existing facade has no task-creation form.
