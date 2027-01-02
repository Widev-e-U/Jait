# Tools, consent, and execution

## Tool discovery and dispatch

- Start with the Rust [tool registry](../../packages/gateway-rust/src/tools/registry.rs) and [chat bindings](../../packages/gateway-rust/src/runtime/chat_tools.rs). Follow provider discovery and invocation through the [MCP route](../../packages/gateway-rust/src/routes/mcp_server.rs). For external servers, see the [MCP runtime](../../packages/gateway-rust/src/runtime/external_mcp.rs).
- After changing a name, schema or visibility rule, check discovery and invocation for the affected providers. Use the [tool testing guide](../tool-testing.md) and the [Rust tool policy tests](../../packages/gateway-rust/tests/binary_tool_policy.rs).

For an explicitly identified chat or thread belonging to the resolved user, both MCP catalogs expose `tools.execute` with the same filtered session tools. Direct calls still use the advertised server. Each scripted call goes through the gateway executor with the session's permissions. Inferred and unbound connections retain their catalog limits.

For local Rust provider chats, the [provider adapter](../../packages/gateway-rust/src/runtime/channels_mount.rs) verifies a live ordinary chat before offering email, plan, thread, meeting note and agent profile tools. Personal and project chats use the same check. Tool search, the Jait catalog and scripted calls use the same session permissions. The [mail service](../../packages/gateway-rust/src/runtime/mail_tools.rs) checks the owner and tool settings again before acting. A session ID alone does not grant mailbox access. The [tool policy tests](../../packages/gateway-rust/tests/binary_tool_policy.rs) exercise both chat types with an isolated account.

### Rust chat discovery

Start with the [Rust query bindings](../../packages/gateway-rust/src/runtime/query_tools.rs). The active session determines which tools enter discovery. The [catalog](../../packages/gateway-rust/src/tools/catalog.rs) resolves feature references against that list and the provider's direct bindings. Check `toolAvailability` independently of the page and its account connection. A `directTools` entry names the server that handles the action. It grants no permissions and adds no scripted executor.

To browse by category, call `tools.list` and pass one of its returned category names as `category`. The [native filter](../../packages/gateway-rust/src/tools/meta_tools.rs) applies after the visibility check. The `network` category includes machine lookup and `skills` includes permitted workflow actions.

For a machine question use `network.machines` and follow `nextOffset`. The [inventory](../../packages/gateway-rust/src/services/network_inventory.rs) supplies both chat and the Network map. It keeps paired device grants separate from saved addresses, earlier port observations and temporary evidence from Network SSH operations. Chat reads local records without running Docker, a scan or an SSH client. `computer.targets` covers connected desktops only.

[Skill lookup](../../packages/gateway-rust/src/runtime/skills_mount/discovery.rs) uses the live registry and authorized reader. Search and read respect source restrictions, manual invocation requirements, enabled flags and worker pins. Exercise the [binary discovery scenarios](../../packages/gateway-rust/tests/tool_policy/discovery.rs) when changing visibility or routing.

### Agent machines

For approved work use `machine.list` and `machine.run` in an authorized project. The [setup guide](../agent-machines.md) describes the difference between passive discovery, enrollment and an active grant. The [Network view](../../apps/web/src/components/network/machines/machine-panel.tsx) calls the [typed client](../../packages/api-client/src/agent-machines.ts) and [owner routes](../../packages/gateway-rust/src/routes/machines.rs). Passwords go through the private enrollment body only.

Follow the [tool definitions and reviewer](../../packages/gateway-rust/src/runtime/machines/tools.rs) through the [consent executor](../../packages/gateway-rust/src/security/consent_executor.rs), [transactional admission](../../packages/gateway-rust/src/services/machines/store.rs) and [job supervisor](../../packages/gateway-rust/src/runtime/machines/jobs.rs). The [transport](../../packages/gateway-rust/src/runtime/machines/transport.rs) rechecks the owner and destination. The [health loop](../../packages/gateway-rust/src/runtime/machines/doctor.rs) owns opt-in recovery. The [paired relay test](../../packages/gateway-rust/src/ws/remote_ops/machines.rs) runs in process without binding a server.

Run `bun run test:gateway:batch --lib machines` with the [local Rust settings](release-deployment-rust.md#local-rust-verification). Exercise the embedded worker with `python3 scripts/artifact-retention.py --run machine-worker -- python3 -B packages/gateway-rust/tests/machine_worker_test.py -v`. The [UI scenarios](../../tests/e2e/agent-machines.spec.ts) use the Network fixture and sample accounts.

### Searching for several tools

Reuse the tools already available in the turn. When several capabilities are missing, send one `tools.search` request with a separate string for each search.

```json
{
  "queries": ["codegraph.status", "codegraph.query", "codegraph.path"],
  "limitPerQuery": 2
}
```

The [Rust discovery handler](../../packages/gateway-rust/src/tools/meta_tools.rs) ranks each query independently against the same visible tools. Read `data.results` in input order. Each entry has a `query` and an ordered `names` array, which is empty if nothing matched. Look up each name in `data.matches` for the full definition. A shared definition appears once with the score and matched terms from its first occurrence.

A batch accepts 1–8 nonblank queries of up to 512 characters each. The default is three matches per query. Choose a whole number from 1 to 20 for `limitPerQuery` and keep the number of queries times that limit at or below 40. Reduce the limit or split larger requests.

When a batch exceeds the native chat result limit, Jait can omit the parameter schemas from the transcript. The model still receives the authorized tools through its tool list. If the reduced result is too large, lower `limitPerQuery` or split the batch. Direct and MCP requests keep the full definitions.

For a single search, keep using `query` and optional `limit`. Each form uses its own limit field. Search does not execute tools or grant permission.

## Consent

- Follow [ConsentAwareExecutor](../../packages/gateway/src/security/consent-executor.ts), [ConsentManager](../../packages/gateway/src/security/consent-manager.ts), and the [consent routes](../../packages/gateway/src/routes/consent.ts) when changing execution policy or interactive approvals.
- If the change alters which calls wait for consent, check how the original call resumes or cancels and where the effect executes. Start with the [executor tests](../../packages/gateway/src/security/consent-executor.test.ts) and [consent workflow tests](../../packages/gateway/src/routes/consent-workflow.test.ts).

### Rust chat runtime mode

The Rust gateway records the chat's launch preference during [session creation](../../packages/gateway-rust/src/routes/sessions.rs). The session state and consent handlers apply owner updates to [active ACP turns](../../packages/gateway-rust/src/runtime/chat_acp.rs) and their [project tool grants](../../packages/gateway-rust/src/runtime/acp_mcp.rs). The [binary chat regression](../../packages/gateway-rust/tests/binary_thread_turns.rs) checks that the next ACP permission request uses Full access after an owner update during the turn.

The [Rust chat instructions](../../packages/gateway-rust/src/runtime/chat_instructions.rs) tell the agent to evaluate external requests before calling a tool in Full Access. A routine public search can proceed. When unsure about the destination, disclosure or consequences, ask in chat and wait for agreement. Use [user.ask](../../packages/gateway-rust/src/tools/user_ask.rs) when available. Keep the external call out of the same batch. A refusal or no answer leaves it unsent.

The [consent executor](../../packages/gateway-rust/src/security/consent_executor.rs) checks authority independently. Only a live chat grant carries Full Access through the [provider bridge](../../packages/gateway-rust/src/runtime/channels_mount.rs). Web searches, fetches and enabled external MCP calls within that grant skip the approval strip. Supervised calls keep their review policy. The [web adapter](../../packages/gateway-rust/src/runtime/query_tools/web.rs) checks the destination and credentials in both modes. Preserve separate checks for agent actions, devices and message delivery. See the [request scenarios](../../openspec/changes/honor-full-access-external-requests/specs/action-authorization/spec.md).

### Agent outgoing actions

[The agent action check](../../packages/gateway/src/security/agent-outgoing.ts) applies to saved agents, threads and sub-agents using the TypeScript gateway. Ordinary web reads, local work and internal Jait messages receive no extra prompt. Connected mailbox changes, external messages, web writes, some browser interactions and recognized publishing commands require individual approval. For eligible requests, “Approve forever” saves a separate account grant for repeat calls in the same execution session with the same tool and inputs. Settings → Tools can revoke it. Ordinary chat grants never authorize outgoing agent actions. Matching arguments do not guarantee identical effects if external state or referenced file contents change. Treat external extensions as unverified, even for apparent reads. The gateway skips these requests during bulk approval and cancels on rejection or timeout.

This policy classifies tool operations. It does not inspect network traffic or identify a trusted LAN. Scripts, native provider tools, redirects and requests that change state through read endpoints can escape classification. A strict boundary requires isolated workers with direct network access disabled and a gateway that mediates permitted reads and approved writes.

### Chat approval across reconnects

In **Projects & Chats**, the waiting-for-approval indicators for a background chat and its project should remain visible while an approval is pending, including after reload. Both should clear when the last request resolves and stay clear after another reload.

- The [gateway WebSocket test](../../packages/gateway/src/ws.test.ts) checks that the pending approval snapshot contains only requests for sessions the caller can access and that a new subscription returns an empty snapshot once the requests are gone.
- The [Playwright test](../../tests/e2e/chat-approval-indicator.spec.ts) drives the sidebar through approval events and reloads. It injects approval state over the app's WebSocket and covers the rendered indicators. Use the gateway test to verify who can receive the actual snapshot.

Run the relevant checks from the repository root. See [Contributing](../../CONTRIBUTING.md) for setup.

```bash
bun run test packages/gateway/src/ws.test.ts -t 'returns pending approval IDs only for accessible sessions and clears on reconnect'
env -u FRONTEND_URL -u API_URL node tests/e2e/scripts/run-isolated.mjs bun run test:e2e chat-approval-indicator.spec.ts --project=chromium
```

The browser runner prints the artifact directory for the run under `.jait/artifacts/playwright-shards/`. For a regression fix, record the failing assertion and the result of rerunning the same assertion after the fix.

## Tracked terminal commands

- [Terminal behavior](../terminal-execution.md) defines the user-facing contract. Start with `createJaitTerminalTool` and `createTerminalRunTool` in [terminal-tools.ts](../../packages/gateway/src/tools/terminal-tools.ts). The defaults and bounds for `yieldTimeMs` are in [command-wait.ts](../../packages/gateway/src/lib/command-wait.ts).
- Follow a yielded command to the [background command monitor](../../packages/gateway/src/services/background-command-monitor.ts) for completion, and to [terminal.execution](../../packages/gateway/src/tools/terminal-execution.ts) for inspect and cancel. Check the [terminal surface](../../packages/gateway/src/surfaces/terminal.ts) when the process lifecycle or terminal reuse changes.
- A wait-policy change affects the tool schema, returned running state, and completion behavior. Check [terminal tool tests](../../packages/gateway/src/tools/terminal-tools.test.ts) and the [cross-gateway terminal contract](../../tests/contract/tests/gateway_rust_terminal_execution.rs) when changing shared behavior.
