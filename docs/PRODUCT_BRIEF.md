# godmode product brief

## Owner intent

The owner wants an independent product in the spirit of Synara's polished agent-workspace design, not a fork. The implementation should use the recommended pragmatic stack: Tauri 2 + Rust core + React/TypeScript frontend. The owner cares strongly about speed: both interface responsiveness and fast direct communication with model providers.

The working team should think beyond a basic scaffold. It must design the tools, plugins, skills, orchestration model and supporting infrastructure needed for excellent long-term work.

## Product thesis

AI coding tools are fast but untrustworthy, expensive and opaque. godmode should be a local-first control plane that makes agentic development fast, reviewable, portable and cost-transparent.

## Non-negotiables

1. **Fast provider access**
   - direct-to-provider streaming where possible;
   - no unnecessary proxy;
   - persistent connections;
   - cancellation on every running turn;
   - parallel independent provider/model calls;
   - latency and cost metrics visible in-product.

2. **Local-first control**
   - project data stays local by default;
   - SQLite for local state;
   - provider accounts/keys remain user-controlled;
   - cloud sync is optional and later.

3. **Task-centric orchestration**
   - one task owns one line of work;
   - each task can have isolated Git worktree, terminal, browser, diff, checks and delivery state;
   - parallel tasks must not overwrite one another;
   - workers/subagents should be visible, stoppable and reviewable.

4. **Reviewability**
   - checkpoints before destructive changes;
   - diffs are first-class;
   - independent review/security passes;
   - evidence from tests, browser and terminal is attached to task results.

5. **Extensibility**
   - plugin system for panels/tools/themes/commands;
   - skill system for repeatable agent procedures;
   - MCP support;
   - reverse-engineering tools as first-class integrations;
   - safe permission/capability model.

6. **Design quality**
   - polished dense developer workspace;
   - fast keyboard-first navigation;
   - theme system with owner-customizable themes;
   - visual language inspired by high-quality agent workspaces but not copied.

7. **Provider/runtime coverage**
   - first-class support for the owner's expected coding providers and runtimes: Codex/OpenAI, Claude/Claude Code, Z.ai/GLM Coding Plan, Kimi/Moonshot coding plans, Devin CLI/API-style runs, Qwen/DashScope or Qwen-compatible cloud/token access, OpenRouter and Ollama;
   - support both subscription/CLI-agent runtimes and direct API/token providers where technically possible;
   - make provider capabilities, auth state, cost model, latency and limitations explicit instead of pretending all providers are identical.

## Initial MVP boundary

The first useful version should be a control plane with an editor surface, not a full IDE replacement. The implementation-ready interpretation of this boundary is narrowed in `docs/P0-SPEC-ADDENDUM.md`; where this brief sounds broader, the addendum's P0/P1/P2 staging controls implementation order.

- projects and task threads;
- provider/model picker for accounts/runtimes actually verified in the current milestone;
- P0 provider adapter infrastructure: mock fixture, direct OpenRouter/Ollama path and one CLI-agent probe boundary; broader Codex/OpenAI, Claude Code, Z.ai/GLM, Kimi/Moonshot, Devin-style and Qwen-compatible support is staged P1 according to `docs/PROVIDERS.md`;
- chat/turn streaming with cancellation;
- token/cost/latency meter;
- Git worktree per task;
- file tree, Monaco editor, diff viewer;
- integrated terminal surface;
- browser preview only as a disabled P1 placeholder in P0; working browser evidence/control is P1;
- extensibility manifest format and schema-valid sample tool/plugin/skill contracts; executable plugin/MCP proofs are post-P0 hardening.

## Explicitly later

- full VS Code extension compatibility;
- cloud sync/teams/billing;
- mobile;
- pure Rust UI;
- marketplace distribution.

## Engineering preference

Rust crates should be small and purposeful. Async runtime: Tokio. Local API: Axum or Tauri commands/events as appropriate. SQLite through a maintainable Rust layer. Use mature crates for file watching, ignore-aware scanning, tree-sitter, Git and serialization.

## Team instruction

The initial Orca worker team runs on SWE-2.1 High. Workers should produce concrete artifacts in the repo, not just advice. Every worker must state what it changed, how it verified it, and what remains risky.
