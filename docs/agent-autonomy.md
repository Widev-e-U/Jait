# Event-driven work for saved agents and teams

**Technical proposal for both gateways.** Give any saved agent an ongoing responsibility, the sources it may observe, and a way to resume work when something changes. Keep the existing reporting hierarchy. Choose the workspace and any Git identity for each assignment. Start with a team that can prepare a meeting on a machine without Git installed.

The gateway stays available while agents sleep. It watches a connected account once, matches changes to authorized rules, and starts a model only when there is a reason to act. A closed browser should be fine. A sleeping host cannot dispatch work. Show the host, last successful sync, gaps and next check in Jait. An always-on installation can run this same gateway.

## Trying the first implementation

Set `JAIT_AGENT_AUTONOMY=1` on one gateway before startup. The switch defaults to off. Keep the TypeScript gateway as the production runtime. Use a separate test database for Rust. Migration 100 installs the shared tables, indexes, views and triggers. Disabling the switch stops the new consumers and hides the controls. It preserves saved rules, work and results. Database triggers for saved rules can still record internal changes. Pause specific rules before maintenance if they should remain paused when the gateway restarts.

1. Open a saved agent’s profile in Agents. Choose the Jait provider and a configured model, save the profile and enable scheduled tasks.
2. In **Responsibilities**, choose **Add**. Try **Run once** with a text-only request first. Use **Review** to check the audience, then **Activate**. Each run uses the selected model and may incur provider charges.
3. For an ongoing rule, choose a connected account and calendar for meetings, a mailbox for inbox mail, or a joined conversation for Messenger. Messenger also needs assistant access. Chat memory takes the originating chat session ID. Job and reminder rules take their respective IDs.
4. To share the source with specialists, choose an existing team room and select the permitted agents. Every participant needs a Jait profile, membership and permission for that source. The model can ask up to four questions per turn, with up to three levels of follow-up. A participant can join a given work item once. Results and editable notes stay in the owner's work view. Posting a separate assignment in the team room shares its result with that room.
5. Choose **Refresh** to see a change, expand a work item to read its notes or open the Thread, and use **Pause** to stop further turns. Pausing discards an in-flight answer. Removing a subscription deletes its queued work. Previously recorded Thread activities remain in history.

The authenticated API uses `GET` and `POST` on `/api/persona-agents/:id/subscriptions`. The mutation actions are `preview`, `create`, `pause`, `remove`, `note` and `retry`. Subscription changes require the current revision. Editing notes or retrying uses the work item's note revision. Rules support paired `quietStartUtc` and `quietEndUtc` hours, `expiresAt` in epoch milliseconds and `leadMinutes` for calendar events. The default daily limit is eight claimed turns per agent across responsibilities, counted in UTC. It does not cap other Jait usage.

Webhook creation returns a secret once. Send it over HTTPS in `X-Hook-Token` to `POST /hooks/responsibilities/:id`. Send a JSON object with string `item`, string `revision` and an epoch-millisecond `timestamp` within five minutes of gateway time. Repeated item and revision pairs are deduplicated while receipts are retained. The hook accepts change identifiers only. It cannot supply a prompt or select an agent. The token authenticates the request. Per-payload signatures are still proposed.

### Current boundaries

- A general turn runs without a shell, project, Git identity, tools or write access to connectors. The selected model receives the permitted excerpts. The existing project execution path still handles explicitly scoped project assignments. General team assignments currently support text only. Third-party CLI providers cannot run these private turns.
- Inbox and Messenger listeners start with a baseline, then inspect recent changes. They read up to 50 inbox summaries or 200 visible incoming messages. Calendar reads the next seven days and rejects a potentially truncated 250-event snapshot. Polls do not guarantee complete history across outages. A gap requires review. Memory listeners only use records with captured chat provenance. Each rule and source item has its own work history. There is no automatic association across mail, meetings and conversations.
- Memory, reminder and job rules still require IDs. A conversational rule editor, an approval broker for external effects, independent Git event adapters, complete catch-up and operational measurements remain future work. The design below describes the wider target. The feature switch does not establish production readiness or Rust replacement coverage.

### Project reviews in the Rust gateway

For an active goal in a local project, a change to an open milestone can prompt its owner to review it. If a delegated assignment ends and ordinary team coordination has no response queued, the coordinator can review the outcome. A previous delivery can still say “blocked” after its Thread ends. The scheduler checks whether work or recovery is still active. An explicit stop stays in effect.

Migration 102 stores one pending review per user, agent and room. Relevant changes replace a pending timer. A decision can start supervised work, stay idle or request another check in 15 minutes, an hour or a day. Waiting starts no Thread. The gateway checks for due events and follow-ups every five seconds. Startup and periodic checks also catch missed work, so restarting a gateway with eligible saved agents can start a run.

The saved agent needs a current assignment or an authorized adaptive rule. Before starting a Thread the gateway checks the project, profile, workload and permissions again. Private subscription rules keep their separate provider restrictions. See the [design](../openspec/changes/restore-project-agent-checks/design.md) and [isolated tests](../openspec/changes/restore-project-agent-checks/verification.md).

## What the user sets up

> Prepare my client meetings 30 minutes beforehand. Watch the client room and the work mailbox for changes. Ask the scheduling and account specialists for help. Give me one private brief. Ask before contacting anyone.

Save that agreement as a **responsibility** with a user-approved purpose, owner agent, optional team room, source grants, trigger rules, output audience, allowed actions, budget and expiry. It can cover many meetings. Each occurrence gets its own work record. Show the rule, a preview of what would match, and the proposed access before activation. A manual assignment needs no subscription.

1. Calendar sync finds a meeting. Jait sets a timer for that occurrence. Moving it replaces the timer. Cancelling it invalidates pending work.
2. At the deadline the coordinator opens a private Thread. It sets the room goal and assigns availability to the scheduling specialist and open decisions to the account specialist. Both can work at once.
3. A client posts a change in an approved Messenger room. The person responsible for that conversation gets a follow-up on the same work. The scheduling specialist can ask the account specialist a question directly. A reply resumes the requester. The manager need not relay each exchange.
4. A relevant email arrives while the account specialist is busy. Jait records it and schedules one follow-up. The agent checks the latest authorized source and its notes. A permitted memory correction can invalidate a fact in the draft through the same mechanism.
5. The manager checks the evidence and the coordinator delivers one private brief. An external reply stays a draft unless the existing consent path authorizes sending. Stale timers and the team's own acknowledgements do nothing.

A shared room must be authorized for what appears there. Give colleagues the minimum task details they need. If the room cannot see the underlying email, keep it in the private Thread and share only an approved conclusion. Multiple simultaneous meetings cannot replace one another's room goal. Use separate authorized rooms for concurrent goals or queue the next goal while the room is busy. Private preparation may proceed independently.

## Separate who, where and what

Keep the [session model](map/chat-sessions-threads.md) and [team rules](team-chat.md). The saved profile supplies identity, reporting line, model, tools and skills. A room defines who can participate. A Thread runs a task. A work record links the reason, target, progress and next wake to that Thread across restarts. It introduces no second conversation runtime or permanent model process.

Today the [TypeScript workspace resolver](../packages/gateway/src/index.ts) can pick the first owned repository. [Team dispatch](../packages/gateway/src/routes/team-chat.ts) and [team self-checks](../packages/gateway/src/services/team-chat.ts) can require a directory. [Rust team execution](../packages/gateway-rust/src/routes/team_execution.rs) checks the room's project ID and path before dispatch. The [worktree helper](../packages/gateway/src/tools/thread-tools.ts) already skips non-repositories. The coupling starts earlier, at admission.

Add an explicit workspace choice to the assignment and persist it on the work record and Thread. Check it on start, steering, restart, delegation and remote execution.

| Choice | Behavior |
| --- | --- |
| General, the default for new unbound work | No project, repository, Git tools, project instructions or inherited terminal credentials. Use only approved Jait operations. If a provider needs a directory, allocate private per-work storage with no host project mount. Never fall back to the gateway's current directory. |
| Project | Resolve an explicitly selected owned project on its execution node. Permit scoped files and tools. A folder can contain a repository without granting Git operations. |
| Git project | Select the project and repository, branch and worktree rules, review workflow and the acting agent's identity. Reuse conflict checks, [GitHub App connections](../packages/gateway/src/services/agent-github-apps.ts) and existing publication approvals. Keep the agent's Git author and committer attribution and its bot identity for remote operations. Never substitute personal credentials. |

A single person can prepare meetings and review code. The latter assignment can use a project-specific skill and Git workflow. The former cannot resolve that project's token. Keep existing profile `repositoryIds` readable for old clients and migrate explicit task and room bindings. Preserve already-bound Threads. List ambiguous legacy fallbacks for owner selection before enabling new background work. Never silently change which checkout an active task writes to.

## Observe once and route selectively

Use the current SQLite database as the durable queue. In-process signals only reduce latency. The [HookBus](../packages/gateway/src/scheduler/hooks.ts) is in memory. The [agent hook](../packages/gateway/src/routes/hooks.ts) and [gateway wiring](../packages/gateway/src/index.ts) can accept a payload and emit an event without creating a durable assignment. Keep those endpoints compatible. Add a scoped ingress for subscriptions.

Every agent can have listeners. Each listener needs an explicit owner, account or resource boundary, event kind and destination. Treat permission to notice a change, read its contents, share a result and change the source as four separate decisions. Intersect the owner’s grant with the agent’s tool scope, the assignment, the current connector permissions and any inherited handoff limits. A manager can narrow this scope when delegating. A room rule can name a coordinator or a particular member. Resolve the recipient at dispatch and recheck membership. One source change can notify several authorized agents, but designate one responder per responsibility and conversation. Other listeners receive context, a digest or a distinct task. Default to no listeners on upgrade.

| Source | Proposed producer and delivery behavior |
| --- | --- |
| [Messenger](../packages/gateway/src/services/messenger-service.ts) | Capture joined, authorized room events by account, room and event ID in the sync path. Reconcile from history where available. Wait for successful decryption before content matching. The current notification callback can announce undecryptable events and suppress older ones. Preserve notifications separately. |
| [Incoming channels](../packages/gateway/src/channels/manager.ts) | Apply existing pairing, sender and group checks. Consume commands and approval replies first. Choose one reply path so the ordinary assistant and a saved agent cannot both answer. |
| [Email](../packages/gateway/src/services/email/service.ts) | The current ten-minute, 30-message inbox cache is a UI optimization. Track changes per account and folder with [Gmail history](https://developers.google.com/workspace/gmail/api/guides/sync), [Microsoft Graph delta](https://learn.microsoft.com/en-us/graph/delta-query-overview) or IMAP mailbox generation and message IDs. Poll with backoff where push is unavailable. Route new mail and replies by conversation. Exclude own sends by default. |
| [Calendar](../packages/gateway/src/services/calendar/service.ts) | Add incremental reads for subscribed calendars using [Google sync tokens](https://developers.google.com/workspace/calendar/api/guides/sync) or Graph delta. Compare device snapshots only within their covered range. Track occurrence, revision, timezone and cancellations. A partial fetch cannot prove deletion. |
| [Memory](../packages/gateway/src/db/schema.ts) | Emit save, correction, expiry and removal references from committed mutations. The current memories table lacks an explicit user ID. Add verified owner and concrete project or contact binding before enabling events or retrieval for that row. Leave ambiguous historical records out. Deletions invalidate derived context without replaying deleted text. Exclude self-writes and housekeeping by default. |
| Jait work | Publish changes in Todos, reminders, Jobs, approvals, Thread outcomes, team assignments, milestones and blockers. Preserve current delivery owners. Observe an existing handoff by its ID rather than dispatching it twice. |
| Project and external sources | Offer GitHub, CI, file changes and custom webhooks as optional adapters. Bind ingress to the configured owner and source, verify the provider's signature or scoped secret, enforce size and replay limits, and acknowledge after commit. Payloads cannot choose credentials, agents, tools or instructions. |

A new adapter declares its kinds, safe filter fields, stable change key, source lookup, authorization check, replay limits and health. Start with exact matches, sets and time offsets. Match account, room, sender, folder, calendar or topic before fetching any content. Optional System One classification can narrow authorized candidates. It cannot grant access. Exclude untrusted source text from instructions.

On first connection, establish a baseline without replaying an entire inbox. Schedule relevant upcoming deadlines. On a cursor gap, reconcile a bounded window, deduplicate known changes and report any unfilled gap. Prefer push as a prompt to sync. Poll when inbound access is unavailable. Local dispatch time and provider sync delay are separate measurements.

## Durable delivery and continuity

Use short database transactions. A source change has a key such as `(owner, source, resource, kind, revision)`. A calendar occurrence also has a stable identity across moves. Include the account in the source key. Keep provider cursors opaque and separate from event IDs.

| Proposed storage | Invariant |
| --- | --- |
| `agent_subscriptions`, `agent_source_cursors` | Store an approved, versioned rule and grants separately from the account's synchronization progress. An agent can request a change. Only the owner can expand access. |
| `agent_events`, `agent_event_receipts` | One event per source change. One receipt per event, subscription and recipient. Retain minimal references and provenance, with expiry. Avoid copying mail bodies, calendar descriptions and secrets. |
| `agent_work`, `agent_wakes` | One open record per owner, agent, responsibility, scope and business item, such as a meeting occurrence. Store room and goal revision if applicable, Thread ID, state, pending reasons, due time, retry count, lease generation and causal parent. Keep one pending wake per work item and purpose. |
| `agent_notes` | One private, revisioned notebook per owner, agent and work scope. Persist the last verified facts, open questions, evidence references, next step and waiting condition. Use conditional writes by revision so parallel Threads cannot overwrite each other's notes. |
| `agent_usage`, `agent_effects` | Reserve budget before starting and account for actual use. Give each intended external action a stable ID, approval binding, request digest, outcome and provider receipt where available. |

**Work states.** A ready item becomes claimed, then running. It can finish, wait for a source or deadline, wait for approval, or stop with an actionable blocker. A decision or a matching event can return the item to ready. Cancellation and completion retire its outstanding waits. A fresh request for a closed item gets a new work ID.

For example, number the receipts for one item as they arrive. A worker that claims through receipt 100 saves 100 as its upper bound. Receipt 101 can arrive while it works. On completion, advance the processed count only to 100 and only if the lease generation still matches. This leaves 101 ready for another turn. If that worker loses its lease, its late completion cannot overwrite a successor’s checkpoint.

**Delivery protocol**

1. Write a local change and its event together. For external sync, commit the page of changes and cursor together. If the source uses separate storage, use its replay mechanism and record the gap when replay is impossible. A process callback alone is best effort.
2. Match only rules active for this owner and change. Insert the receipt and update pending work in one transaction. Duplicate receipts do nothing. Index by owner, source and kind, then by state and due time. Keep a bounded retention policy for events and retain deduplication keys through the replay window.
3. When due, claim work atomically with a short lease and increasing generation. Check the owner halt, pause, grant revision, current membership, goal revision, provider capabilities, limits and existing Thread state. Reserve budget and bind a unique delivery ID before launching. Never hold a SQLite write lock across model, tool or network calls.
4. Reuse an eligible Thread only for the same owner, agent, scope, authority and item. Otherwise start a clean Thread. A busy Thread gets one pending follow-up carrying the new references. Preserve the existing per-agent delivery limit and one active turn per Thread. Fairly schedule owners and apply backpressure to noisy sources.
5. Checkpoint notes, outcome, consumed event range and next wake together. A wake that arrived mid-run remains pending. Reject stale lease holders. After a crash reconcile the recorded Thread, approval and operation receipts before retrying. Reclaim abandoned pre-launch claims. An uncertain external send needs provider reconciliation or review. Never promise exactly-once external actions.
6. Recheck permissions before source reads, handoffs and effects. Revocation cancels stale work and removes inaccessible material from future context. Start a clean provider session if old context is no longer authorized. Pause holds work. The [owner-wide stop](../packages/gateway/src/services/agent-control.ts) also cancels active execution and invalidates outstanding grants. Only explicit resume can restart it. Revalidate and merge the backlog on resume.

Keep the notebook separate from [long-term memory](memory-model.md). Give each agent an index of active work and a separate page for each assignment. A private page can survive a Thread restart without entering another project’s prompt. Render a small editable summary in the agent's private view. Let the owner inspect, correct and clear it. Share evidence intentionally through the room. A notebook edit never starts a memory-trigger cycle. A new Thread loads only the relevant checkpoint, current assignment, fresh evidence and permitted durable memory.

## How the team stays active

- **Authority follows the hierarchy.** The user owns the goal. The coordinator sets criteria, managers delegate and verify, and specialists own milestones. Only the coordinator closes the shared goal with evidence and independent verification. Reporting lines do not grant access to accounts or private conversations.
- **Conversation follows the work.** Within an authorized room, allow a peer question or review without routing it through the manager. Persist a question ID, requester Thread and expected respondent. A matching answer resumes that requester once. Keep ordinary discussion passive. Use the existing manager review for results, verification and blockers. A new event about an unrelated item cannot replace the active goal.
- **Agents can notice work independently.** An approved rule can let a specialist prepare a draft or investigate a change directly. If it falls outside the current mandate, the specialist proposes new work to its manager or the user. It cannot grant itself a larger mission. A solo agent uses its private Thread.
- **Break cycles.** Carry origin, root event and parent delivery IDs through writes, handoffs and retries. Suppress self-echoes, repeated evidence and duplicate replies. Enforce depth, per-root work and per-agent daily limits across the whole chain. Escalate a stalled dependency once.

## Adaptive wakeups

Allow a Thread to finish with a condition, a deadline or both. For example, wait for the account specialist's answer until 09:00 in the user's timezone. Register the wait and its timeout together. The first valid answer or timeout consumes the wait. Late evidence can update the work without repeating the escalation.

The gateway computes the accepted time using quiet hours, timezone, minimum delay, retry backoff, daily run and token limits, and the responsibility's expiry. Save the UTC deadline and original timezone. Replace superseded timers by revision. A model can propose a time, never set the budget. Show why a request was moved or held.

Keep [Jobs](../packages/gateway/src/scheduler/service.ts) for user schedules. Feed scheduled, manual, event and self-requested work through the same admission checks. Use a timer for the next deadline plus startup and periodic database scans. When a rule creates an earlier deadline, signal the timer to recompute it. For migrated responsibilities replace the blanket 30-minute model check with a cheap scan for missed events, overdue waits and stranded work. Keep legacy routines running until explicitly migrated. Idle agents should cost no model calls.

## Isolate autonomous actions

Start with gateway-managed model calls and an allowlist of typed tools. For work that needs no arbitrary code, avoid launching a shell or browser. Apply the same read, disclosure and write checks to connector calls and to the chosen model destination. Scope data before putting it into model context.

For shell work, extend [SandboxManager](../packages/gateway/src/security/sandbox-manager.ts) with a required isolated execution policy. Start on Linux with [networking disabled](https://docs.docker.com/engine/network/drivers/none/), a restricted user, resource limits and a dedicated work directory. Exclude host home, credential files, container sockets, gateway database and unrelated mounts. A provider with unrestricted native tools, an external MCP server, an unmediated browser or a remote node must meet the same policy or remain unavailable for this mode.

Use a gateway broker, a small service that performs approved operations on the worker’s behalf. Give each run a private local channel such as a Unix socket. Accept typed requests like “read this message” or “send this approved draft”. Validate the run, current grant, resource, operation, destination and payload. The broker owns credentials and executes the request. Keep tokens out of prompts and arbitrary command environments. For Git, perform authenticated network operations in a trusted adapter. Supply only non-secret attribution to the worktree.

Keep [existing consent checks](map/tools-consent-execution.md). Bind approval to the exact action and destination, invalidate it on changes, and audit redacted outcomes. Deny arbitrary tunnels. Validate destinations and resolved addresses, block unauthorized private endpoints and disable automatic redirects or validate each hop using the [OWASP guidance](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html). An HTTP method or shell command pattern cannot establish the business effect. If isolation is unavailable, show the blocker and keep the work pending.

## Build the TypeScript and Rust paths together

Keep one behavior specification and two native implementations. Use the existing SQLite store, API clients, WebSocket notifications and Thread runtime. Start without another server, queue service, vector database or per-agent container fleet. A dedicated always-on gateway can use the same local database design. Running two dispatchers on different machines against copies of that database would duplicate work.

| Boundary | TypeScript gateway | Rust gateway |
| --- | --- | --- |
| Rules and APIs | Zod contracts in `packages/shared`, typed calls in `packages/api-client`, Fastify routes | Serde request and response types with equivalent validation, Axum routes and the same JSON examples, defaults, errors and limits |
| Storage | [Drizzle and SQLite](../packages/gateway/src/db/connection.ts), additive [migrations](../packages/gateway/src/db/migrations.ts) | [rusqlite DatabaseWorker](../packages/gateway-rust/crates/db/src/db/worker.rs) and [reviewed migration plan](../packages/gateway-rust/crates/db/src/db/migrations.json), matching indexes and transaction boundaries |
| Scheduling | Service started and stopped with the gateway, bounded async dispatch, existing [self-check](../packages/gateway/src/services/persona-self-check.ts) and Jobs integrations | [Application lifecycle](../packages/gateway-rust/src/runtime/application.rs), Tokio timer and bounded channel, cancellation, [self-check](../packages/gateway-rust/src/services/persona_self_check.rs) and scheduler integrations |
| Teams and execution | [TeamChatService](../packages/gateway/src/services/team-chat.ts), Thread start, send and steer, [AgentControl](../packages/gateway/src/services/agent-control.ts) | [Team service](../packages/gateway-rust/src/services/team_chat.rs), [delivery runtime](../packages/gateway-rust/src/routes/team_execution.rs), [AgentControl](../packages/gateway-rust/src/services/agent_control.rs) |
| Outbound operations | [Agent action policy](../packages/gateway/src/security/agent-outgoing.ts), consent and broker | [Agent action policy](../packages/gateway-rust/src/security/agent_outgoing.rs), [sandbox](../packages/gateway-rust/src/security/sandbox_manager.rs), equivalent consent and broker contract |

**Check dispatch in each gateway.** [TypeScript](../packages/gateway/src/server.ts) calls the Thread start route. [Rust](../packages/gateway-rust/src/services/persona_self_check.rs) can start supervised project work after a second permission check. The [native ledger](../packages/gateway-rust/native-coverage.json) still marks self-check and team chat partial. Verify provider invocation, scoped tool execution, cancellation, completion and recovery before extending these paths to new triggers.

### Proposed client and tool contract

Expose an owner-scoped source catalog, rule preview, create, update with revision, pause and delete under `/api/agents/:agentId/subscriptions` and related routes. Return the effective scope, supported events, sync health, next wake and unavailable capabilities. Let agents read their own checkpoint, update it by revision and request a wait for their current work. Bind agent and work IDs from the authenticated Thread. Do not expose a generic “run as agent” webhook.

Example of a saved rule after the owner has selected the sources and grants. References are opaque. The gateway resolves and validates them.

```json
{
  "version": 1,
  "responsibilityId": "meeting-prep",
  "target": { "agentId": "coordinator", "roomId": "client-team" },
  "workspace": { "kind": "general" },
  "source": { "kind": "calendar", "grantId": "work-calendar" },
  "when": { "kind": "occurrence.start", "offsetMinutes": -30 },
  "groupBy": "occurrenceId",
  "output": { "audience": "owner", "notify": "exceptions" }
}
```

Other rules can target different agents. Link messages to an occurrence only through a known conversation or an explicit association. If the match is ambiguous, keep it in the authorized agent's private inbox for triage. Never merge cases based on a similar subject alone.

In Chat, let the user describe the responsibility and review the rule. In Agents, show **Listening to**, **Waiting for**, **Next check**, **Working notes**, **Allowed actions** and **Pause**. In the activity view, link source → matched rule → agent → Thread → handoff → result or approval. Derive visibility for each viewer. A private source can remain hidden from the room. Keep routine successes quiet and surface one actionable question or blocker.

### Delivery sequence and release checks

Ship each slice behind a disabled-by-default switch. Add paired fixtures under [contract tests](../tests/contract) with a fake clock, connector, model and action sink. Compare durable rows and observable outcomes across separate databases. Keep TypeScript in production and allow only one live consumer. For comparison, replay sanitized fixtures with outbound effects disabled.

1. **General work and real execution.** Split workspace admission from identity in both gateways. Prove a manager can assign, two specialists can exchange a question and answer, and a manager can verify one result without a repository. Prove an explicitly bound Git task still uses its own identity and worktree. Test existing and remote Threads.
2. **Durable events, notes and waits.** Start with synthetic events and internal handoffs. Test duplicate input, a burst during execution, restart between claim and launch, a missed timer, a stale note write, revoked access, pause, halt, exhausted budget and a cyclic handoff. No external actions yet.
3. **Isolated execution and source controls.** Enforce the broker before granting unattended connector or shell access. Verify a worker cannot reach the network directly or obtain credentials. Test modified approvals, blocked destinations, unsupported providers and uncertain sends. Add owner-scoped memory provenance before memory listeners.
4. **Real meeting workflow.** Enable calendar and Messenger first, then mail, scoped memory, remaining internal sources and signed hooks. Verify disconnect and catch-up, encrypted events, recurring meeting changes, no duplicate channel response, one private brief and zero unapproved sends. Add Git event adapters as an independent project option.
5. **Operational checks.** Measure queue age, source lag, wake-to-start time, model use, suppressed duplicates, backlog fairness and database growth alongside active chats. Test upgrade and rollback on a copied database, disable new intake and drain or hold pending work before switching runtimes. Follow [Rust verification](map/release-deployment-rust.md#local-rust-verification), [coverage](gateway-rust-replacement-board.md#coverage-claim-gate) and [migration gates](gateway-rust-replacement-board.md#dependency-waves-and-gates) before claiming parity or changing production routing.

The first useful release is complete when a team can prepare that brief while the UI is closed, recover after a gateway restart, explain each wake, and stop immediately on request. The same saved agent can then take a separately authorized Git assignment without carrying client context into it.
