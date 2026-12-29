# Saved agent runtime specification

This describes the implementation in the December 22, 2026 local deployment. The [autonomy design and roadmap](agent-autonomy.md) describes the longer-term architecture.

## Live configuration

The production service runs the TypeScript gateway. Local build `f30cc5d70701fcdb-1797970724339` passed activation and the running process has `JAIT_AGENT_AUTONOMY=1`. At verification, the live database held eight saved profiles, zero responsibility subscriptions, and zero responsibility work items. Existing chats, team deliveries, and self-checks have their own execution paths. Activating the gateway does not enroll profiles in connector events or assign new work.

## Identity, workspace and execution

A saved profile belongs to a user and defines a persona, provider and model, reporting relationship, and optional work configuration. A Thread is an execution record associated with a profile. A room defines the audience and shared coordination context. A responsibility defines a purpose, one source scope, and any peers allowed to help.

- **Direct chat.** A user message starts a turn in the saved agent's conversation. This uses the chat runtime and its usual provider, tools, consent, and scope.
- **Team delivery.** Executable room messages such as addressed assignments, questions, and reviews can create or steer a Thread for a recipient. Discussion, results, verification, and blocked updates are passive messages. The reporting tree is used by hierarchy rooms. Explicit rooms have their own membership list. Goals and milestones retain owners, evidence, and revision, with manager authority enforced by the room service. Agent-led goal completion requires verification from another agent.
- **Self-check.** The TypeScript runner sweeps on startup and every 30 minutes. Checks can also be requested manually or triggered by team coordination. Eligibility depends on pauses, the owner's stop state, whether the agent is busy, and available evidence. The decision considers recent addressed messages and work, relevant goals or milestones, linked jobs, and profile instructions. It may stay idle, act on eligible work, review an authorized work source, or prepare a user update. An idle check creates no execution Thread. Startup suppresses recently dispatched checks. Responsibility results are excluded from the self-check's recent Thread evidence.
- **Responsibility.** The owner activates a rule on a profile. This creates a durable subscription scoped to a particular source and audience. Eligible events create or update work for that rule. A manual rule creates its initial work item on activation.

Project-scoped team execution uses its authorized workspace, provider, and consent rules. With autonomy enabled, a general team assignment or general self-check uses Jait's private completion path when there is no authorized project directory. A configured repository on the profile does not supply a workspace for those turns. Responsibility turns always use private completion. It calls the selected Jait model with bounded text and no tool registry, shell, working directory, Git identity, connector credentials, or resumable provider session. Third-party CLI providers require the separate, scoped execution path. Project and Git access are specific to work with that authority.

Sources: [self-check](../packages/gateway/src/services/persona-self-check.ts), [team coordination](../packages/gateway/src/services/team-chat.ts), [private runner](../packages/gateway/src/services/agent-runner.ts).

## Responsibility rules and event delivery

Open the profile's **Responsibilities** view. **Review** checks the rule and shows who can receive source evidence. **Activate** persists it. The API checks the owner, active Jait profile, explicit source permissions, and any selected room and peers. Reporting to someone does not grant access to that person's evidence. A rule can name up to eight peers. A rule can also set an expiry, a pair of UTC quiet hours, calendar lead time, and a daily run limit.

| Source | Scope and wake condition |
| --- | --- |
| Manual | One immediate item for the new rule. The turn can request a later wake. |
| Calendar | One account and calendar. Polls a seven-day window. New or changed events become due at the later of observation time and start minus lead time. Default lead time is 30 minutes. A disappeared event cancels its pending work, and calendar revisions invalidate work based on the earlier version. A potentially truncated 250-event snapshot is rejected. |
| Email | One account's inbox. The first snapshot establishes a baseline. Later changes are detected in up to 50 message summaries. |
| Messenger | One joined conversation with assistant access. The first snapshot establishes a baseline. Later changes are detected in up to 200 visible incoming messages. |
| Memory | One originating chat session. The database emits changes for memory with captured ownership and chat provenance. |
| Reminder | One reminder ID. The database emits content or status changes. An inactive state cancels its pending work. |
| Job | One scheduled-job ID. A run leaving `running` emits an event for that run. |
| Webhook | One opaque subscription ID. A successful authenticated request carries item and revision identifiers and a fresh timestamp. There is no request field for instructions or recipient selection. |

TypeScript checks sources and the work queue on startup and on a two-second tick. Healthy in-memory snapshots are refreshed no sooner than five seconds for Messenger and sixty seconds for email and calendar. These are polling intervals. A missing or stale snapshot, detectable history gap, or failed permission check blocks connector work. Polling is bounded and offers no complete replay across outages.

The queue lives in SQLite. An event matches the owner, source and resource. It is deduplicated and routed to matching active rules. A subscription, source item, and agent identify a work row. Repeated changes to one item update its pending revision. If newer non-calendar changes arrive during a run, the follow-up uses the latest pending revision. Distinct source items have separate rows. Cross-source matching, such as connecting an email thread with a meeting for the same customer, is outside the current implementation.

Sources: [source adapters](../packages/gateway/src/services/agent-sources.ts), [scope schema](../packages/shared/src/agent-autonomy.ts), [migration 100](../packages/gateway/src/db/migrations.ts), [queue and result queries](../packages/gateway/src/services/agent-work.json).

## Claim, completion and recovery

1. A due `ready` or timed `waiting` item can be claimed only while its rule and grants are valid. Quiet hours, expiry, an owner stop, or conflicting work can prevent dispatch. The daily counter is shared by the agent's responsibilities and counts each claim, including retries. The rule being considered supplies its limit, from 1 to 48 with a default of 8. The counter resets by UTC day and applies solely to responsibility claims.
2. A claim moves the item to `running`, reserves a two-minute lease, and records the work generation and event sequence. The TypeScript runner permits up to four concurrent turns, with one active responsibility per agent. A turn has a 90-second deadline. The runner rechecks authority and revisions while the model runs, then verifies that its evidence is still current before committing.
3. The model receives the purpose, persona, latest scoped evidence, saved note, change count, any incoming question, and permitted peer answers. It returns a structured note and result, optionally a wait or questions. Notes are limited to 4,000 characters, results to 12,000, and a timed wait to 5–1,440 minutes. Successful results and notes stay in the owner's work view. The runner also records the result in a private Thread. No connector write or room post is performed by this completion path.
4. A turn can request help from up to four approved peers. The same item can involve each agent only once, and the request chain has a maximum depth of three. Peer work is durable and uses the same scoped source. The requester becomes eligible again when all of its children reach `done` or `blocked`. Notes, results and peer questions commit together. With no pending question or wait, the work becomes `done`. Another revision can reopen it.
5. A failed turn records a generic blocker. The retry delay is one minute per attempt. After three attempts, the item becomes `blocked`. On restart, an expired lease becomes eligible again or blocks if its attempts are exhausted. The gateway rejects a stale result after a pause, scope change, note revision, or loss of authority. A user can retry or edit the checkpoint in the work view. Removing a rule deletes its queued work, while recorded Thread activity follows Thread retention.

The rule endpoint is `GET` and `POST /api/persona-agents/:id/subscriptions`. Its action names are `preview`, `create`, `pause`, `remove`, `note`, and `retry`. Rule mutations check the subscription revision. Note edits and retries check the work item's note revision. The webhook endpoint is `POST /hooks/responsibilities/:id`. It accepts `item`, `revision`, and an epoch-millisecond `timestamp` within five minutes of gateway time, using `X-Hook-Token`. The token is returned at creation and stored as a digest. A successful webhook response confirms acceptance, independent of when the model finishes.

Sources: [work state and output validation](../packages/gateway/src/services/agent-work.ts), [runner and deadlines](../packages/gateway/src/services/agent-runner.ts), [HTTP contract](../packages/gateway/src/routes/agent-work.ts).

## Rust gateway

The Rust tree contains a flag-gated responsibility service, source adapters, and background startup wiring. It uses the shared responsibility queries and prompt contract from the TypeScript tree. Its team runtime also has a general-work branch. The local deployment and runtime checks in this specification cover TypeScript. Rust remains under development and its production cutover requires the repository's migration and coverage gates.

The [Rust scheduler](../packages/gateway-rust/src/services/persona_self_check.rs) considers running and blocked threads, queued and running deliveries, active direct chats and recovery records. A historical blocked delivery whose thread has ended does not keep an agent busy. An interruption alone does not authorize another run.

For a [project check](../packages/gateway-rust/src/services/persona_self_check/project.rs), the decision can consider a member's open milestones and saved adaptive rules on an active team goal. The runner checks the owner's local project, profile, tool limits and current assignment again before starting a supervised thread. A provider with its own tools can run only an unrestricted project check. Private checks and responsibility events keep their existing provider limits.

## Project review triggers in the Rust implementation

The [pending review queue](../packages/gateway-rust/src/services/persona_self_check/reviews.rs) applies to active project goals in reporting hierarchies. It adds no subscriptions and changes no saved agent settings.

| Change | Who can assess it |
| --- | --- |
| A milestone gains an owner or becomes actionable | The current owner |
| A worker's milestone becomes blocked or met | The coordinator, within existing duties |
| A qualifying delegated assignment ends without a queued response | The coordinator, if the assignment and its permissions still match |
| A decision chooses to wait | The same agent can reassess after 15 minutes, an hour or one day |

The gateway stores one pending review per user, agent and room. A new qualifying event replaces a pending timer. Repeated edits to notes alone create no event. When the last actionable milestone moves to another person, the room update removes the previous owner's reminder. Anyone who still owns an actionable milestone keeps their reminder. A five-second check reads due records from the database, and the normal startup and periodic reviews provide a fallback. A quiet project without adaptive rules can wait six hours after an idle decision. An agent separately following adaptive rules can reassess at the normal interval. A failed decision backs off, then returns to periodic review. A busy agent waits. The checks confer no permission to work.

For example, an old milestone note may say a worker is running while the current assignment has ended. The coordinator receives bounded assignment statuses for the current goal. The project decision and the resulting thread both exclude private conversations and raw thread errors. An unexplained interruption can prompt a review. Explicit owner and tool stops stay passive. The gateway neither replays historical cancellations as new events nor resumes an interrupted worker based on a timer.

These rules cover local project reviews. They do not expand private connector access, change the provider for a live task, or turn the project review into an external notification. See the [design and research](../openspec/changes/restore-project-agent-checks/design.md) for scope and trade-offs.

Sources: [Rust responsibility service](../packages/gateway-rust/src/services/agent_work.rs), [Rust source adapters](../packages/gateway-rust/src/services/agent_work/sources.rs), [Rust startup](../packages/gateway-rust/src/runtime/application.rs), [migration gates](gateway-rust-migration.md).
