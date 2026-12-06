# Chat, sessions, and threads

## Chat turns

- Start at the gateway's [chat routes](../../packages/gateway/src/routes/chat.ts) for send, queue, and streaming behavior. On web, [useChat](../../apps/web/src/hooks/useChat.ts) handles the stream and reconciles it with session snapshots. The [API client](../../packages/api-client/src/client.ts) also exposes a send path.
- If you change request fields, queued replies, or event ordering, trace the gateway response through `useChat` and any other caller of the changed endpoint. Start verification with the [hook tests](../../apps/web/src/hooks/useChat.test.ts) and the [streaming E2E spec](../../tests/e2e/chat-streaming-auth.spec.ts).

## Sessions and history

- Start at the [session routes](../../packages/gateway/src/routes/sessions.ts), [SessionService](../../packages/gateway/src/services/sessions.ts), and [shared session types](../../packages/shared/src/types/session.ts) for the durable chat record. For persisted per-session settings such as chat mode or view, follow [SessionStateService](../../packages/gateway/src/services/session-state.ts) and the web [useSessionStateSync](../../apps/web/src/hooks/useSessionStateSync.ts) hook.
- For recorded-message lookup, follow [SessionSearchService](../../packages/gateway/src/services/session-search.ts) or [ChatTracesService](../../packages/gateway/src/services/chat-traces.ts). Changes to persisted messages or visibility can affect replay, search, and trace output. See the [tool lookup procedure](../../CONTRIBUTING.md#looking-up-a-jait-chat) and [session service tests](../../packages/gateway/src/services/sessions.test.ts).

## Execution threads

- Start at [ThreadService](../../packages/gateway/src/services/threads.ts) and the [shared thread types](../../packages/shared/src/types/thread.ts) for worker lifecycle and activity. The [thread routes](../../packages/gateway/src/routes/threads.ts) and [thread tools](../../packages/gateway/src/tools/thread-tools.ts) both enter this area. For routing decisions, follow the [thread router](../../packages/gateway/src/services/thread-router.ts).
- For a lifecycle change, check both entry points and the [recovery behavior](../thread-recovery.md). Use the [thread route tests](../../packages/gateway/src/routes/threads.test.ts) and [thread tool tests](../../packages/gateway/src/tools/thread-tools.test.ts).
