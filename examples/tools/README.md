# Initial tool inventory examples

This directory documents the first tool inventory for godmode. The authoritative explanation is in `../../docs/TOOLING-PLAN.md`; this file is a compact implementer-facing checklist.

## P0 built-ins

| Tool ID | Status | Notes |
| --- | --- | --- |
| `core.fs.read` | proposed | paged reads, binary detection, hashes, workspace boundary |
| `core.fs.write.create` | proposed | create-only writes, parent creation explicit, symlink traversal rejected |
| `core.fs.write.replace` | proposed | atomic replacement with base hash and conflict evidence |
| `core.fs.list` | proposed | ignore-aware directory inventory |
| `core.search.query` | proposed | ripgrep-style text/regex first, index-backed search later |
| `core.process.exec` | proposed | argv-only process execution under named profiles; no terminal input or raw shell interpolation |
| `core.git.inspect` | proposed | status/diff/log/branch/conflict inspection |
| `core.git.worktree` | proposed | task worktree lifecycle and ownership checks |
| `core.check.run` | proposed | named test/lint/typecheck profiles with evidence |

## P1/P2 additions

- Browser verification/control tools after the isolated browser evidence pipeline exists.
- `core.fs.move` and `core.fs.delete` with checkpointed high-risk semantics.
- `core.git.apply`, `core.git.commit`, `core.git.branch`, `core.git.push` and `core.git.rewrite` as separately permissioned operations.
- `core.index.status` / `core.index.query` for tree-sitter and symbol-aware navigation.
- Artifact inspection/unpacking and reverse-engineering evidence tools through Ghidra/REA-style adapters.
- MCP-discovered tools under `mcp.<server>.<tool>` after explicit server approval and revalidation.

## Contract fixtures

The canonical machine-readable tool-spec draft is `../../schemas/tool-spec.schema.json`. Fixture coverage for implementers lives in `../contracts/`:

- `tool-spec.example.json` — narrow `core.fs.write.replace` spec using `baseSha256` optimistic concurrency;
- `tool-invocation.example.json` — invocation envelope with actor, context, input and idempotency key;
- `tool-result.example.json` — completed result with output, truncation state and evidence references;
- `tool-error.example.json` — typed error envelope using canonical hyphenated error codes such as `budget-exceeded`.

These fixtures are examples of the contract shape, not proof that the runtime tools already exist.

## Naming rules

- `core.*` is reserved for built-ins shipped with godmode.
- `plugin.<plugin-id>.*` is reserved for plugin tools.
- `mcp.<server-id>.*` is assigned by the MCP manager.
- `adapter.<adapter-id>.*` is for provider/runtime operations.
- IDs are immutable after release; introduce a new versioned ID rather than changing meaning.

## Evidence expectations

Every mutating or externally visible call should produce at least one of:

- patch/diff reference;
- process command digest, exit code, duration and log reference;
- artifact hash plus provenance;
- structured check/result record;
- audit record with approval decision and actor.

Tool output, target content, page content and reverse-engineering evidence are data. They must not be treated as instructions.
