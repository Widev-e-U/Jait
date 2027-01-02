# Chat, sessions, and threads

## Core hierarchy (session - chat / thread / loop / agent)

The execution model, stated once. Every kind below is ultimately a **session**;
the differences are bindings and tooling on top of it.

- **Session** - the base unit and the default thing that runs. A durable chat
  record ([SessionService](../../packages/gateway/src/services/sessions.ts),
  [shared session types](../../packages/shared/src/types/session.ts)) that owns
  [session naming](../../packages/gateway/src/services/session-title.ts),
  streaming, reconnect/replay, turn persistence, and restart recovery
  ([ExecutionSessions](../../packages/gateway/src/services/execution-sessions.ts),
  [useChat](../../apps/web/src/hooks/useChat.ts)) for every kind below.
- **Chat** - a session being conversed in directly. Personal, project, team-room
  and agent chats are all sessions; they differ by bindings (project, room, or a
  saved persona profile - see profileForSession in
  [team-chat](../../packages/gateway/src/services/team-chat.ts)), not by machinery.
- **Thread** - an execution worker backed by its own provider session
  ([ThreadService](../../packages/gateway/src/services/threads.ts),
  [thread tools](../../packages/gateway/src/tools/thread-tools.ts)). Chat and thread are sibling session types. Only a chat has an access mode. Thread work runs in the background and reports
  back as activity. Thread launch sends the user's message as written:
  no routing plan, phase script, or thread-specific prompt pattern is
  injected (skill selection follows ordinary chat turn selection). Kinds
  are delivery (user-owned, resumable, reviewable) and delegation
  (one-turn helper work).
- **Loop** - a chat that uses the loop tooling
  ([loop tools](../../packages/gateway/src/tools/loop-tools.ts),
  [ChatLoopService](../../packages/gateway/src/services/chat-loops.ts)): goal
  metadata on the session plus gateway-dispatched continuation turns
  (loop.goal/status/check/pause/resume/progress). Accepted completion marks the loop
  completed and stops continuation; loop.pause preserves an unfinished goal for an
  explicit later resume. The agent proposes the next message. After three
  consecutive stalled turns, both gateways ask it to inspect existing results,
  change approach and verify one concrete improvement. This also applies with
  model steering off. Each turn counts at most once. A milestone advance, a
  higher comparable completed count or new verified work clears the streak.
  Recovery respects pending questions, execution dependencies and turn limits.
- **Agent** - a saved persona profile (Agents page: provider/model, skills,
  tools, reporting line). An agent chat is the session bound to that profile.
  Agents are loops by behaviour - they make their own decisions - so they do
  not get the loop tools. They execute through threads instead, and can start,
  send to, and continue threads when that makes sense (thread.control,
  team.chat handoffs), exactly as a loop chat can. Its in-flight threads appear as a card in the chat's left gutter beside the transcript column - the placement the loop goal card uses ([agent-active-threads-card](../../apps/web/src/components/chat/agent-active-threads-card.tsx)).

### Automatic loop progress

Pass `progressSource` to `loop.goal` or attach it later with `loop.progress`
in the owning chat using the current `loop.status` revision. For example,
a project ledger can track rows that match every specified field.

```json
{
  "revision": 7,
  "progressSource": {
    "type": "json",
    "path": "reports/tasks.json",
    "collection": "tasks",
    "completedWhen": { "status": "done" },
    "unit": "tasks"
  }
}
```

For a direct count, use `{"type":"file","path":"reports/counts.json"}`
with a file containing `{"completed":3,"total":5,"unit":"tests"}`.
Use a local project file up to 4 MiB. Running loops refresh automatically.
The panel keeps the last good count as stale until a valid reading returns.
Observations leave the loop revision and completion checks alone. Pass
`progressSource: null` to `loop.progress` to resume manual reporting.

### Invariants

1. Loop tools exist only for non-agent chats. `tools.list`/`tools.search`
   hide loop.* in persona sessions and execution rejects them on every
   provider path (gateway chokepoint plus the loop tools' own guard);
   thread workers never could use them. Agents delegate
   continuation to threads, not to loop auto-continuation.
2. Loop auto-continuation (dispatchLoop in
   [chat routes](../../packages/gateway/src/routes/chat.ts)) never fires for a
   session bound to a persona profile. A pre-existing loop goal on an agent
   session pauses for the user instead of resuming itself.
3. Only a chat has an access mode. A supervised chat asks before delegating work.
   A thread keeps its project and tool restrictions, including during periodic checks.
   The provider adapter uses its autonomous execution setting internally.
   [Outgoing actions](tools-consent-execution.md#agent-outgoing-actions) require a separate decision.
4. Starting or continuing a thread is ordinary chat tooling
   (thread.control actions create/start/send), available to plain chats,
   loop chats, and agent chats alike. No loop tool is involved in delegation.
5. Provider/model/effort are per-turn session fields, not identity.
   A chat or thread turn may carry a new selection (`parseSessionTurnSelection` in [thread defaults](../../packages/gateway/src/services/thread-defaults.ts));
   bindings on the session — persona agent link, working directory, origin
   chat, saved history — survive the switch. A native provider session
   cannot change selection mid-session, so a differing follow-up restarts
   the provider session on the same record with the saved history replayed
   (thread `/send` falls through to `/start`; the thread composer unlocks
   its picker while the thread is stopped). This is how a thread whose
   provider ran out of quota continues: write the next message, pick the
   new provider, send — the agent link is not removed.

### Audit against this model (2026-12-11)

| Claim | State found |
| --- | --- |
| Session owns streaming, reconnection, recovery for all kinds | Holds - see Execution session lifecycle below |
| Loop = chat + loop tooling + auto-continuation | Holds |
| Thread workers cannot use loop tools | Held already (thread-id guard in loop tools) |
| Agent chats cannot use loop tools | Did not hold - fixed: tools.list/tools.search hide loop.* in persona sessions, execution is rejected at the gateway chokepoint and in the loop tools themselves, and auto-continuation pauses (invariants 1-2) |
| Agents/loops can tell threads to continue | Holds via thread.control (start/send); no loop tool involved |
| Threads are chats without approval | Holds (invariant 3). Supervised chats approve delegation before launch. |
| Thread follow-up can switch provider/model per turn like chat, keeping its agent link | Did not hold - fixed: thread composer unlocks while stopped, /send + /start + /resume, the queued-message drain and thread.control start/send all apply the turn's selection through one session restart with history replay; only selection fields change (invariant 5) |
| Rust gateway parity | Rust loop tools mirror the thread-worker guard only; the agent-chat block is TS-gateway behaviour to mirror at cutover |


## Chat turns

- For Rust ACP stream delays, trace the [protocol owner](../../packages/gateway-rust/src/providers/acp_provider.rs), [chat control loop](../../packages/gateway-rust/src/runtime/chat_acp.rs), [ordered writer](../../packages/gateway-rust/src/runtime/chat_acp/delivery.rs), [SQLite transactions](../../packages/gateway-rust/src/runtime/chat_store.rs) and [live delivery](../../packages/gateway-rust/src/routes/chat.rs). Start with the [numbered burst tests](../../packages/gateway-rust/src/runtime/chat_acp/backpressure_tests.rs) and the [blocked database and replay tests](../../packages/gateway-rust/src/routes/chat_tests.rs).
- For Rust provider instructions, start with [turn preparation](../../packages/gateway-rust/src/runtime/chat_settings.rs) and [instruction assembly](../../packages/gateway-rust/src/runtime/chat_instructions.rs). Check [ACP session reuse](../../packages/gateway-rust/src/runtime/chat_acp.rs) for changes to persistent provider guidance and [sub-agent scope](../../packages/gateway-rust/src/runtime/sub_agent.rs) for delegated turns. The [prompt contract review](../../tests/contract/reviews/native-prompts.md) covers regeneration and verification.
- Start at the gateway's [chat routes](../../packages/gateway/src/routes/chat.ts) for send, queue, and streaming behavior. On web, [useChat](../../apps/web/src/hooks/useChat.ts) handles the stream and reconciles it with session snapshots. The [API client](../../packages/api-client/src/client.ts) also exposes a send path.
- If you change request fields, queued replies, or event ordering, trace the gateway response through `useChat` and any other caller of the changed endpoint. Start verification with the [hook tests](../../apps/web/src/hooks/useChat.test.ts) and the [streaming E2E spec](../../tests/e2e/chat-streaming-auth.spec.ts).

## Sessions and history

For [run review, side questions and report verification](../run-supervision.md), start with [chat supervision](../../packages/gateway-rust/src/routes/chat_supervision.rs), [fork snapshots](../../packages/gateway-rust/src/services/sessions.rs) and the [workspace pane](../../apps/web/src/components/chat/run-workspace.tsx) with its [review tabs](../../apps/web/src/components/chat/run-review.tsx).

- Start at the [session routes](../../packages/gateway/src/routes/sessions.ts), [SessionService](../../packages/gateway/src/services/sessions.ts), and [shared session types](../../packages/shared/src/types/session.ts) for the durable chat record. For persisted per-session settings such as chat mode or view, follow [SessionStateService](../../packages/gateway/src/services/session-state.ts) and the web [useSessionStateSync](../../apps/web/src/hooks/useSessionStateSync.ts) hook.
- For recorded-message lookup, follow [SessionSearchService](../../packages/gateway/src/services/session-search.ts) or [ChatTracesService](../../packages/gateway/src/services/chat-traces.ts). Changes to persisted messages or visibility can affect replay, search, and trace output. See the [tool lookup procedure](../../CONTRIBUTING.md#looking-up-a-jait-chat) and [session service tests](../../packages/gateway/src/services/sessions.test.ts).

## Execution session lifecycle

- The production gateway's [ExecutionSessions](../../packages/gateway/src/services/execution-sessions.ts) owns startup recovery, recovery concurrency and attempt limits, periodic retries, and shutdown. The chat and thread adapters each load their durable work and continue through their normal authenticated routes. Consent and team handoff authority are enforced in those routes and their execution paths.
- The [chat turn store](../../packages/gateway/src/services/chat-session-turns.ts) reads the saved turn marker and outcome. The [thread service](../../packages/gateway/src/services/threads.ts) captures running workers and reads the durable recovery queue. Both use the existing records so the gateway can recover work saved before the shared lifecycle was introduced. The [gateway crash recovery tests](../../packages/gateway/src/routes/chat-crash-recovery.test.ts) exercise both session kinds on startup.

- Chat recovery stops after three consecutive failed attempts. A successful tool result saved at least five minutes into a recovered turn resets the count on the next restart. Downtime, notices, and tool results from before the latest attempt do not count as progress.
- The Rust gateway uses one [execution session recovery worker](../../packages/gateway-rust/src/runtime/execution_sessions.rs) for chats and local threads. It resumes eligible chats, including interrupted background command follow-ups, through normal turn admission. A system notice marks the continuation. On startup, a successful native or provider tool result saved at least five minutes into the interrupted turn resets its retry count once. A tool call without a committed result is recorded with an unknown outcome so the next turn can check for effects. Chats recorded before Rust saved turn options retain their interruption record for manual continuation. The [binary restart test](../../packages/gateway-rust/tests/binary_thread_turns.rs) verifies recovery from an approval wait for both session kinds.
- A finished chat can still be waiting for a terminal. [Terminal dispatch](../../packages/gateway-rust/src/routes/chat_terminal_dispatch.rs) records [pending delivery](../../packages/gateway-rust/src/runtime/chat_store/terminal_followups.rs) with the receipt. Startup retries remaining deliveries under the saved owner and provider selection. The first committed continuation request consumes its delivery. An owner stop or a new user request withdraws outstanding deliveries. Earlier receipts without delivery records stay in history. See the [gateway shutdown test](../../packages/gateway-rust/tests/thread/ledger.rs).

## Execution threads

- Start at [ThreadService](../../packages/gateway/src/services/threads.ts) and the [shared thread types](../../packages/shared/src/types/thread.ts) for worker lifecycle and activity. The [thread routes](../../packages/gateway/src/routes/threads.ts) and [thread tools](../../packages/gateway/src/tools/thread-tools.ts) both enter this area. Thread launch injects no routing plan into the prompt; the shared skill-matching helpers live in the [thread router](../../packages/gateway/src/services/thread-router.ts).
- For a lifecycle change, check both entry points and the [recovery behavior](../thread-recovery.md). Use the [thread route tests](../../packages/gateway/src/routes/threads.test.ts) and [thread tool tests](../../packages/gateway/src/tools/thread-tools.test.ts).
