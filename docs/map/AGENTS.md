# Jait System Map

Start with the behavior you want to change. Each page links to the owning code or guide and lists the first places to check for downstream effects.

| If you are changing… | Open |
| --- | --- |
| Session vs chat vs thread vs loop vs agent ownership | [Core hierarchy](chat-sessions-threads.md#core-hierarchy-session---chat--thread--loop--agent) |
| Sending, queuing, streaming, or reconnecting a chat | [Chat turns](chat-sessions-threads.md#chat-turns) |
| Chat history, session state, search, or traces | [Sessions and history](chat-sessions-threads.md#sessions-and-history) |
| Restart recovery for chats or threads | [Execution session lifecycle](chat-sessions-threads.md#execution-session-lifecycle) |
| Starting, routing, or stopping an execution worker | [Execution threads](chat-sessions-threads.md#execution-threads) |
| A tool name, schema, registration, or how a provider sees it | [Tool discovery and dispatch](tools-consent-execution.md#tool-discovery-and-dispatch) |
| Agent machine connections, scheduling, recovery and private displays | [Agent machines](tools-consent-execution.md#agent-machines) |
| Approval or execution authority | [Consent](tools-consent-execution.md#consent) |
| A missing or stale waiting-for-approval indicator after a chat reconnects | [Chat approval across reconnects](tools-consent-execution.md#chat-approval-across-reconnects) |
| Terminal initial wait, timeouts, inspection, or cancellation | [Tracked terminal commands](tools-consent-execution.md#tracked-terminal-commands) |
| A version bump, public publishing, or local gateway activation | [Public releases](release-deployment-rust.md#public-releases) or [Local deployment](release-deployment-rust.md#local-deployment) |
| Rust gateway parity, resource limits, or cutover readiness | [Rust gateway migration](release-deployment-rust.md#rust-gateway-migration) |

Chats and threads are execution session kinds. A chat handles conversation, and a thread handles a worker run. Persistent personas and teams are managed under Agents. The TypeScript gateway serves production.

When ownership moves, update the affected route here and follow it from [the repository entry](../../AGENTS.md) to the current source, guide, or verification check.
