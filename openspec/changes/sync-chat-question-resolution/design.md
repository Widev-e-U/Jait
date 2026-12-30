# Chat question resolution

The gateway sends `user-question.resolved` with the request ID, session ID and status before clearing the separate session wait and waking tool callers. The sidebar tracks both pending questions and session waits. A wait takes priority over the pending flag. The transcript combines tool calls by request ID but only sees tool results.

Keep recent resolutions in bounded, in-memory state for the authenticated client. Use the same state to exclude the matching question wait and to present a pending or resuming question as settled. Match by session and request ID. Keep the identity and wording of the original question. Never infer an answer from a missing snapshot entry or from a title. Unidentified initial calls use their actual tool result.

Treat an accepted local submission and a WebSocket resolution as two observations of one decision. Only the submitting client can supply the accepted answer locally. Other clients can show the status immediately and receive the answer through the usual tool result. Preserve terminal tool results, reset on authentication changes and leave the underlying call history intact.

Check the real web components with a controlled socket, a delayed tool result and a separate wait update. Exercise concurrent requests, stale events, cancellation, rejected submissions and final results. The browser handoff fixture also needs the app's shared gateway listener. Its test should deliver requests through the authenticated fixture socket only.
