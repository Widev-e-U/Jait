## Why
JavaScript extensions installed under `~/.jait/extensions/` (such as `financetracker`, `omniroute`, and `rea`) fail to load and cannot expose callable tools in the Rust gateway:

1. `NativePluginHost` currently imports plugin entry files as Base64 `data:` URLs, so Node.js cannot resolve `node_modules` package imports, relative imports, or `import.meta.url`-relative files (such as `config.json` or bundled runtimes).
2. Setup runs in a one-shot Node process that exits immediately and only records tool names with placeholder `()` handlers, never wiring live plugin tools into the chat, MCP, or `/api/tools` registries and never invoking `plugin.dispose()`.

## What Changes
Replace the stub `NativePluginHost` with a dedicated `plugins_host` runtime in `packages/gateway-rust` that:
- Verifies each confined plugin entry file's SHA-256 digest against the opened entry descriptor before importing its `file://` URL in a dedicated per-plugin Node ESM worker process.
- Captures full tool declarations (descriptions, JSON Schema parameters, risk, consent level, tier, category, discovery metadata) and routes live `execute(input, toolContext)` calls, `AbortSignal` cancellations, `ctx.getConfig()`/`ctx.setConfig()` updates, and `dispose()` cleanup over a framed stdio RPC channel.
- Publishes active plugin tools (owner-scoped, collision-checked, consent-gated) into native chat turns, the Jait `/mcp` endpoint (including `tools.search`, `tools.list`, and `tools.execute`), and `/api/tools` + `/api/tools/execute`, and cleanly disposes plugin workers on disable, uninstall, and gateway shutdown.

## Impact
Changes are confined to `packages/gateway-rust` (new `runtime/plugins_host.rs` and wiring in `application.rs`, `channels_mount.rs`, `tools_mount.rs`, `chat_settings.rs`, and `chat_tools.rs`) plus unit and binary integration tests. Existing `/api/plugins/*` REST contracts, consent rules, owner scoping, and path confinement are preserved. No database schema changes are needed.
