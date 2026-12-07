# godmode agent rules

- This is an independent product. Do not copy Synara branding, proprietary assets, or large code sections from other projects. Open-source ideas may inform architecture, but implementation and visual identity must be our own.
- Keep the project local-first. Do not add required cloud dependencies.
- Never commit secrets, API keys, tokens, `.env` files or provider credentials.
- Prefer small, verifiable increments. Run the narrowest meaningful checks before reporting.
- Rust core owns performance-critical orchestration, provider streaming, indexing, cost metering, process control and Git operations.
- React/TypeScript owns complex interactive UI surfaces inside Tauri.
- Design for extensibility from day one: tools, plugins, skills, MCP servers, reverse-engineering integrations, themes and agent workflows.
- Do not copy large external dependencies into the repo when a maintained crate/package can be used.
- When a decision affects product direction, record it in `docs/DECISIONS.md` with the reason.
