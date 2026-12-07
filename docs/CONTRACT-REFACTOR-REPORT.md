# Contract refactor report — 2026-11-26

## Summary

The temporary pre-contract scaffold has been corrected around a canonical Rust contract layer. `godmode-types` now owns shared wire/domain contracts; `godmode-core` composes them into domain entities, canonical state machines, audit hashing and cancellation handles; adapter/application crate seats now point inward at those contracts. The workspace compiles and the existing mock streaming/cancellation behavior is preserved using normalized provider-stream events.

This slice intentionally did not implement real network providers, secret storage, Git process execution, a cancellation registry, real store query/migration architecture, plugin/tool execution or frontend redesign.

## Canonical contracts implemented

- **Foundational boundary:** added `crates/types` (`godmode-types`) for contracts only, with no business logic. Added non-implementing seats for `crates/store`, `crates/api`, `crates/app` and `crates/orchestrator` so later workers have clear ownership boundaries.
- **Canonical states:** task statuses are `draft`, `queued`, `provisioning`, `running`, `blocked`, `review_pending`, `changes_requested`, `completed`, `failed`, `cancelled`. Worker and turn status enums and transition tables were canonicalized in `godmode-types`/`godmode-core`; legacy `Planning`, `InProgress`, `Review` and `Done` names were removed from Rust and frontend-facing sample types.
- **IDs:** public IDs use UUIDv7-backed typed newtypes. Integer database sequence remains the strict local ordering mechanism per ADR-016.
- **Event envelopes:** `EventEnvelope` is versioned and carries writer-global optional `sequence`, event type, `aggregateType`/`aggregateId`, workspace/project/task/worker/turn references, structured actor, causation/correlation IDs, typed payload, provenance, sensitivity and redaction. The sequence semantics are documented in the type and ADR-023: writer-global local journal order assigned transactionally by the store, not per-aggregate order.
- **Audit:** `AuditEvent` supports schema v1 hash chaining with `prevHash`/`entryHash`. The hash algorithm is SHA-256. The exact canonical preimage is the compact UTF-8 JSON serialization of the public audit event after store-assigned `sequence` is inserted, with `hashChain` containing only `prevHash` and no `entryHash`; object keys are recursively sorted in UTF-8 byte order by an explicit canonical writer independent of serde_json feature flags/input order, `occurredAt` is fixed to RFC3339 milliseconds, array order is significant, and output is lowercase hex. This private canon is distinct from RFC 8785/JCS. `godmode-core` exposes deterministic hash/link helpers.
- **Capabilities/approval/secrets:** object-form capability contract, normalized capability families/actions, restrictive object scopes with standard keys, approval modes without `never`, conservative friction ordering, grant/request/decision types and validated `secret_ref` references are implemented. Unknown scope keys may roundtrip for forward compatibility but are explicitly non-authoritative and never narrow authority.
- **Usage/cost:** usage/cost records support `reported | estimated | unknown | subscription | quota`, integer-or-null micro-USD (`null` is mandatory in unpriced states), pricing catalog version, quota/plan metadata, token/action/timing metadata and a canonical local-zero-cost mapping (`costMicroUsd = 0`, `costStatus = reported`, `pricingVersion = local-no-vendor-charge/v1`).
- **Provider streams:** normalized stream events implement the hardened schema vocabulary: lifecycle, message start/delta/end, tool call start/delta/end, reasoning delta, usage update, quota update, rate-limit update, provider status, permission request, warning, error, cancelled and completed, with typed payload alignment validation. The mock provider now emits this normalized stream shape rather than the old four-event scaffold shape.
- **Evidence/redaction/provenance:** evidence references, retention metadata, locators, sensitivity, provenance source/untrusted-content flags and redaction state/metadata are implemented without storing secret material.
- **Cancellation:** serializable cancellation request/token references and reason/state-carrying runtime `CancellationHandle` semantics are implemented. Provider streams and runtime turns use those handles; the durable store-backed registry remains a later store/runtime responsibility.

## Workspace/dependency plumbing pre-seeded

Root workspace dependency plumbing now includes pinned versions for the next wave:

- `uuid = 1.28.0` with `v7`, `serde`, `std`
- `reqwest = 0.13.5` with `rustls`, `json`, `stream`
- `eventsource-stream = 0.2.3`
- `futures-core`/`futures-util = 0.3.34`
- `jsonschema = 0.63.1` for compile-time schema/example validation tests
- `sha2 = 0.11.2` for audit hash chaining
- `rusqlite = 0.40.2` with bundled SQLite for the store seat
- existing shared `serde`, `serde_json`, `chrono`, `tokio`, `tokio-stream`, `tokio-util`, `async-trait`, `thiserror`, `tempfile`, `ignore`

The provider crate deliberately exposes HTTP/SSE type seats so the direct dependencies are real workspace plumbing rather than unused manifest entries. Other workers should add dependencies only in their own crate manifests using inherited workspace versions; missing workspace-level dependencies should be reported rather than invented independently.

## TypeScript-facing contract bridge

`packages/contracts` was **not** created. Full Rust-to-TypeScript contract generation is too large for this correction slice and would require choosing and validating a generation pipeline. Instead, `crates/types/tests/schema_examples.rs` provides compile-time JSON Schema validation and typed Rust roundtrips for every canonical contract example, including provider-stream examples. `apps/web` received only minimal compatibility alignment of existing task status literals; it must not be treated as a generated or authoritative contract source.

This is the main intentional contract limitation. A future contract/frontend worker should generate `packages/contracts` from the canonical schemas or Rust types and then delete/manual-merge the remaining frontend mirror types under coordinator direction.

## Naming/spec drift resolution

- `apps/web` was retained as the real React/Tauri UI path. `docs/ARCHITECTURE.md` was corrected from the stale `apps/desktop` name; no application directory rename occurred.
- `crates/gitx` was renamed to `crates/git` / `godmode-git`, matching the architecture boundary. This was low-risk because the crate only contained scaffold branch/worktree planning and had no external consumers.
- The pre-existing `schemas/event-envelope.schema.json` contradicted the architecture: it omitted required `aggregateType`, `aggregateId` and structured `actor`, and did not state whether `sequence` was global or per-aggregate. The schema and example were corrected rather than creating a parallel contract. ADR-023 records writer-global sequence semantics.

No unresolved schema contradiction is known after that correction.

## Freeze rule for the next wave

After this refactor lands, `crates/types`, `crates/core` canonical state machines, canonical event/audit/capability/usage/provider-stream/evidence/cancellation contracts are frozen for the next implementation wave. Backend/store/orchestrator workers may compose, persist and enforce those contracts, but must not redefine them. Provider, Git, runtime, frontend and Tauri workers must consume them and report gaps to the coordinator instead of introducing parallel type plumbing. Any required contract change needs coordinator approval and a schema/example/test update in the same change.

## Focused tests added/preserved

- canonical task/worker/turn names and transition tests;
- terminal transition tests;
- UUIDv7 version and process-local ordering tests;
- event-envelope schema/example typed roundtrip, payload/type mismatch and reserved-key negative tests;
- audit canonical SHA-256 hash-link, fixed-precision canonicalization, reserved-key and tamper tests;
- capability ID/scope/approval/cost semantics tests;
- all contract examples validate against their schemas and canonical examples roundtrip through Rust types;
- provider-stream examples roundtrip with payload/type alignment;
- additional provider-stream variants not present as files are validated and decoded;
- serialized canonical examples contain no raw secret-material fields;
- cancellation token reason/state/generation serialization and parent/child cancellation tests;
- mock normalized streaming, usage and cancellation tests preserved;
- existing store task/event seed tests preserved in `crates/store`;
- existing cost, Git planning and indexer tests still pass.

## Verification results

All checks passed in this checkout on 2026-11-26:

- `cargo fmt --all -- --check` — pass
- `cargo test --workspace` — pass
- `cargo clippy --workspace -- -D warnings` — pass
- `npm run typecheck:web` — pass
- `npm run build:web` — pass

The same five checks were rerun and passed after the post-freeze correction pass documented below.

## Coordinator integration note

During integration the strict provider-stream schema from `de2a5d0` exposed two real mismatches in the first contract implementation: legacy cancellation reason names and missing `deltaKind` discrimination for tool-call deltas. The Rust provider-stream contracts, mock provider emitter and schema roundtrip tests were corrected before landing; schema examples now validate strictly in `godmode-types`.


## Selective post-freeze corrections — 2026-11-26

The coordinator selectively lifted the freeze for independent-review defects that made the P0 slice unimplementable. Corrections made here:

1. **Cancellation carries reason/state/generation.** `CancellationReason` is now the single shared hyphenated vocabulary (`user-cancel`, `budget-hard-cap`, `timeout`, `shutdown`, `provider-error`, `unknown`); token references expose optional reason and state; `CancellationHandle` uses interior mutability for `active -> cancel-requested -> cancelling -> cancelled` snapshots and exposes `reason()`/`state()`/`token_ref()`. Provider `ModelProvider::stream_completion` receives the reason-aware handle, the mock provider emits the real cancellation reason rather than always `unknown`, and `RunningTurn::cancel` requires a reason. Generation remains registry-owned, with the contract documenting initial generation 1 and crash-recovery re-registration as durable generation + 1.
2. **Domain event names and payload typing were corrected.** Canonical names are aggregate-hierarchical (`project.created`, `task.created`, `task.status.changed`, `task.turn.started`, `task.turn.completed`, `task.turn.cancelled`, `worker.status.changed`, plus typed extension points already present). The example is a real typed `task.turn.completed` event with `turnId`, typed/non-Object decoding is asserted, and `validate_type_payload_alignment` rejects mismatches while leaving object payloads available only for object-form events/extension types. `TurnStarted` no longer hard-codes `streaming`; it uses `queued` because acceptance/start is pre-stream dispatch.
3. **State-machine crash/race holes were closed minimally.** Turns can move `created -> failed/cancelled` for pre-dispatch crashes/cancels and `cancelling -> completed` when provider completion wins the finalization race. Tasks can fail from `queued`, `blocked` and `review_pending`; these are operational failures, distinct from review-gate `changes_requested`. Workers can move `stopping -> lost` when contact is lost during shutdown.
4. **Usage-cost validation is real.** Rust and schema now require `attempt >= 1`; `reported`/`estimated` require integer `costMicroUsd`; `unknown`/`subscription`/`quota` require null `costMicroUsd` to prevent double-counting budget spend; zero reported local cost requires `pricingVersion: local-no-vendor-charge/v1`. Negative Rust tests cover each invariant.
5. **Audit/event extension-key injection is rejected.** Reserved canonical keys in flattened `additional` maps are rejected during serialization and deserialization of both `AuditEvent` and `EventEnvelope`, preventing silent overwrite. Audit canonicalization is pinned as `godmode-audit-canon-v1`: compact UTF-8 JSON, recursively byte-order sorted keys, fixed RFC3339 milliseconds for `occurredAt`; it is explicitly a private canon, not RFC 8785/JCS.
6. **Permission requests are structured.** Schema, Rust and example now require `capabilityId` plus structured `scopeSummary`; the provider-supplied full capability object was removed from the approval payload. `operation` and `approvalPrompt` remain only as display-only untrusted text, documented in schema and architecture docs.
7. **Actor laundering conversion removed.** `From<CapabilitySubjectKind> for ActorKind` was deleted because task/project subjects are never actors and must not be silently converted to `system`.

Schemas/examples/docs were updated atomically with the Rust changes. The strict provider-stream schema semantics from `de2a5d0` were preserved; only the permission-request payload and usage conditional invariants intentionally changed schema and Rust together as directed.

Correction files changed: `crates/types/src/lib.rs`, `crates/types/src/cancellation.rs`, `crates/types/src/events.rs`, `crates/types/src/usage.rs`, `crates/types/src/audit.rs`, `crates/types/src/capability.rs`, `crates/types/src/provider_stream.rs`, `crates/types/tests/schema_examples.rs`, `crates/core/src/cancellation.rs`, `crates/core/src/events.rs`, `crates/core/src/state.rs`, `crates/core/src/audit.rs`, `crates/providers/src/lib.rs`, `crates/runtime/src/lib.rs`, `schemas/usage-cost-record.schema.json`, `schemas/provider-stream-event.schema.json`, `examples/contracts/event-envelope.example.json`, `examples/contracts/provider-stream-permission-request.example.json`, `docs/ARCHITECTURE.md`, `docs/P0-SPEC-ADDENDUM.md`, `docs/DECISIONS.md`, and this report.

## Remaining intentional gaps

- No real network provider calls, SSE parsing implementation, retries, rate-limit persistence or provider authentication.
- Tauri CSP is still `null`; this must be hardened before real secrets, provider credentials or brokered process execution are exposed through the shell.
- No secret storage/resolution; only secret-reference contract types.
- No durable cancellation registry; only shared cancellation contract and runtime handle semantics.
- `crates/store` is a seed SQLite boundary preserving scaffold behavior, not the final migration/repository/outbox architecture; it does not yet transactionally assign writer-global event sequences or audit hash chains.
- `crates/api`, `crates/app` and `crates/orchestrator` are explicit seats only.
- `crates/memory` is reduced to the durable memory/recall/compaction boundary seat; SQLite persistence seed code moved to `crates/store` rather than remaining in the wrong crate.
- No real Git process/worktree execution; existing deterministic planning seed is preserved.
- No plugin/tool execution, MCP execution, DAG swarm orchestration or browser control.
- No generated `packages/contracts` TypeScript package yet, as described above.
- `apps/web` remains the existing static workbench shell with only contract compatibility edits; frontend redesign belongs to the frontend worker.

## Exact files changed

Modified:

- `Cargo.lock`
- `Cargo.toml`
- `README.md`
- `apps/web/src/components/TaskRail.tsx`
- `apps/web/src/data.ts`
- `apps/web/src/styles.css`
- `apps/web/src/types.ts`
- `crates/core/Cargo.toml`
- `crates/core/src/domain.rs`
- `crates/core/src/events.rs`
- `crates/core/src/ids.rs`
- `crates/core/src/lib.rs`
- `crates/core/src/state.rs`
- `crates/memory/Cargo.toml`
- `crates/memory/src/lib.rs`
- `crates/providers/Cargo.toml`
- `crates/providers/src/lib.rs`
- `crates/runtime/Cargo.toml`
- `crates/runtime/src/lib.rs`
- `docs/ARCHITECTURE.md`
- `docs/DECISIONS.md`
- `docs/IMPLEMENTATION-PLAN.md`
- `examples/contracts/event-envelope.example.json`
- `schemas/event-envelope.schema.json`
- `src-tauri/Cargo.toml`
- `src-tauri/src/main.rs`

Removed/renamed away:

- `crates/gitx/Cargo.toml`
- `crates/gitx/src/lib.rs`

Added:

- `docs/CONTRACT-REFACTOR-REPORT.md`
- `crates/api/Cargo.toml`
- `crates/api/src/lib.rs`
- `crates/app/Cargo.toml`
- `crates/app/src/lib.rs`
- `crates/core/src/audit.rs`
- `crates/core/src/cancellation.rs`
- `crates/git/Cargo.toml`
- `crates/git/src/lib.rs`
- `crates/orchestrator/Cargo.toml`
- `crates/orchestrator/src/lib.rs`
- `crates/store/Cargo.toml`
- `crates/store/src/lib.rs`
- `crates/types/Cargo.toml`
- `crates/types/src/audit.rs`
- `crates/types/src/cancellation.rs`
- `crates/types/src/capability.rs`
- `crates/types/src/common.rs`
- `crates/types/src/events.rs`
- `crates/types/src/evidence.rs`
- `crates/types/src/ids.rs`
- `crates/types/src/lib.rs`
- `crates/types/src/provider_stream.rs`
- `crates/types/src/state.rs`
- `crates/types/src/usage.rs`
- `crates/types/tests/schema_examples.rs`
