# Native history caller evidence

Inspections `f5908751-c5fa-4e72-8f7c-5293f065bdb4`, `651f926e-4cac-45ea-84f8-161f15ebe901` and `b3e060f7-8758-46fe-ac31-d62f5e60ce76` traced the [search service](../../../packages/gateway-rust/src/services/session_search.rs), [trace service](../../../packages/gateway-rust/src/services/chat_traces.rs) and [tool adapter](../../../packages/gateway-rust/src/tools/conversation.rs). The existing ranking test expects owner matches when the supplied current chat is foreign or absent. Explicit target and trace paths omit caller lookup entirely. Owner filters still apply to targets.

Inspections `3b65cf6c-0306-48ce-ba44-dc5b6454c169`, `8ad9cbed-3996-41b1-a544-3e50d6e52ca5`, `708c2146-9879-45a3-a9f1-d299601567ba` and `afb52254-3b6f-407a-a08d-9b5f838af131` checked ordinary chat settings, interactive dispatch, channel grants, project search and exact trace fixtures. Each production registration has the original execution binding available. The tool adapter currently receives a database worker and owner or same-chat scope without that binding. No access to live account history was needed.

## Preimplementation validation

Execution `a2fa6158-3162-4d35-85ac-2b1e6baefc28` on `term-01a2c15b-5334-7fd4-99d9-f6d896f98190` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-history-01a2bd25/strict.log) before implementation. The [initial source digests](../../../.jait/artifacts/bible-history-01a2bd25/baseline.sha256) cover the registration paths, binding, storage services and adapter.
