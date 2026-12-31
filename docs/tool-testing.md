# Tool testing

From the repository root, run the Rust tool tests or select a specific module.

```sh
bun run test:tools
node packages/gateway-rust/run.mjs test --lib tools::code_mode::
node packages/gateway-rust/run.mjs test --lib runtime::preview_docker::
```

## Code Mode

Jait models can call `tools.execute` to chain tool calls and filter results before returning them to the model. MCP clients see `tools_execute` on each server. For a chat or thread with an explicit session ID and matching owner, either connection can run the session’s permitted tools. Unbound and inferred sessions keep the server-specific tool list. OpenCode uses its native sandbox. Direct calls remain available for interactive work and images.

The TypeScript gateway runs an async JavaScript body in a fresh QuickJS worker. For example, on a server with `file.list` you can inspect its schema and return selected fields in a single call.

```js
const matches = await search({ query: "file.list" });
const list = matches.find(tool => tool.name === "file.list");
if (!list) return "file.list is unavailable on this server";
const result = await call(list.name, { path: "." });
return { ok: result.ok, message: result.message };
```

The Rust gateway accepts a Rune body. See [Rust Code Mode](../packages/gateway-rust/README.md#code-mode-and-project-reads) for its syntax and limits.

Each tool goes through the normal permission checks. The gateway allows 16 searches and calls combined, 16 MiB of script memory and three seconds of worker time. Time spent waiting for tools and approvals is excluded. Completed actions still take effect if a later call fails.

## Real browser checks

`bun run test:tools:browser` runs the Rust browser integration test on Linux. It uses the Chromium version selected by the workspace's Playwright dependency. CI prepares that browser in runner temporary storage. The release script uses the installed browser and fails if the executable is missing or the named test does not run.

If Chromium needs to be installed, obtain approval first. For a separate cache, set `PLAYWRIGHT_BROWSERS_PATH` to the same directory during setup and testing.

```sh
node packages/gateway/node_modules/playwright/cli.js install chromium
bun run test:tools:browser
```

The test drives Chromium over its private control pipe with a temporary profile and a fixed loopback page. It checks navigation, history, element lookup, form inputs, reviewed clicks, scrolling, viewport and full-page screenshots, and rejection of a capture for another origin. It leaves the live preview, user profiles and external sites alone. Streaming and browser panel behavior need separate UI checks.

## Historical gateway checks

The following observations describe the earlier TypeScript gateway. They are retained for comparison.

### Reproduced failures and fixes

| Regression | Before | After | Reproduction |
| --- | --- | --- | --- |
| Playwright loading in VM hosts | The evaluated dynamic import lacked an import callback; in-process startup and standalone screenshots failed | Lazy module-relative imports load the gateway dependency; both driver suites pass | `browser-tools-integration.test.ts` |
| Delegated execution routing | Nested tool context omitted `executionNodeId` and `sandboxContainerName` | Both agent tools retain the parent's execution environment | `agent-tool-execution.test.ts` |
| Installer option injection | `--allow-unauthenticated` was accepted as a package and dispatched to the package manager | Leading options are rejected before command execution | `os-tools.test.ts` |
| OS control tool schema | `device`, `controllerDeviceId` and `transport` were absent from both tool aliases' schemas | The schemas expose and validate the payloads their handlers require | `screen-share-tools.test.ts` |

The initial tool baseline had 526 passing tests. The combined release validation passed 4,700 tests (40 skipped) and 13 focused browser UI tests. The UI tests include real noVNC display, takeover typing, reload, and sharing with an isolated gateway and fresh test accounts. Matching browser binaries were absent from the default local cache; validation used a separately installed cache under `/tmp`. This does not install the binaries into the running gateway's default cache or reload the gateway with source changes.

The packaged-driver checks run outside the source checkout and fail if the published bridge helper is missing. The live browser regression test also proves that an attached CDP page is visible and receives keyboard input.
