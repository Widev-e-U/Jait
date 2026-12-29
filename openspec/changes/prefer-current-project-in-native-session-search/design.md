## Context

The [mounted tool](../../../packages/gateway-rust/src/tools/conversation.rs) binds the owner and can restrict a worker to one chat. The [search service](../../../packages/gateway-rust/src/services/session_search.rs) scores messages and thread activities using full-text matches, with recency for ties. It limits each source before merging results. The [native registry](../../../packages/gateway-rust/src/runtime/chat_tools.rs) has the authenticated execution's current session ID.

## Design

1. At the mounted search entry point, use the execution session to load the caller's own chat and its accessible project. Apply a project preference only for an unscoped search in that context. Explicit chat and thread filters and the existing worker restriction retain their current meaning.
2. Apply the preference before limiting each result source and preserve it when merging chat and activity candidates. Use the existing text relevance and recency ordering within each group. A linked thread inherits a project preference from a chat owned by the caller. Match visibility continues to use the current owner filters for both source types.
3. Return only the bounded results and the existing chat, thread and record IDs. The source IDs support follow-up with the existing authorized trace tools. This slice covers a search the agent invokes. Automatic context retrieval, correction and conflict resolution are tracked in the product requirements.

## Verification

Run the mounted search with an older matching project decision, newer matches from another project, a linked thread result, a foreign source and an explicit filter. Check the result limit before and after the merge. Verify the default order and the worker's same-chat restriction. Inspect that the project preference comes from authenticated runtime state.

Strict OpenSpec validation passed in execution `f1c2908a-92b9-4d13-bd29-72849f57e55c`.
