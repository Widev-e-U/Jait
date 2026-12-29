## Context

The coordinator and native provider each shorten tool result text when fitting a request. Both can add a hint for an evidence reference, but ordinary journal-backed native results do not carry one into the request. The owner-scoped conversation tool already accepts exact chat, message and call identifiers. Native transcript projection assigns a stable assistant message ID to the turn that recorded each call.

## Goals / Non-Goals

**Goals**

- Preserve a callable reference to the exact retained tool attempt when the model receives an excerpt.
- Retain the original result and keep current authorization, history and context capacity checks.

**Scope**

Native result excerpts with a known saved source message and call. Older imported references remain readable. Results that were never retained, tools blocked from trace access and provider-owned history keep their existing behavior.

## Decisions

1. Derive the reference from the gateway's persisted source identity for the result. Take the call ID from its matched native tool record. Do not interpret text returned by the tool as a request to choose a source.
2. Keep the trusted reference metadata internal to native projection. Render the trace tool name and exact bounded arguments only when shortening an eligible result. Preserve the reference across repeated shortening. Use the existing generic marker if the reference is unavailable or cannot fit.
3. Reuse the existing `chat.traces` authorization and exact attempt lookup at retrieval time. Maintain ordinary history and tool-result contracts.

## Source identity and request handling

The journal records the start log for each admitted native turn. Transcript projection uses that log to assign the assistant message ID that groups its tool calls. Retain the identity alongside surviving journal results, and resolve the active turn identity from the admitted owner and session before using its saved tool results. The reference does not use a model-supplied message ID or a source identifier found in tool content.

Use the same bounded rendering rule during both request reductions so a second reduction cannot cut through a previously complete reference. Keep internal source metadata out of the model payload. A shortened result may contain only the callable trace reference when that leaves insufficient room for an excerpt.

## Risks / Trade-offs

- A saved trace can become unavailable if its owner, scope or retention changes. The existing lookup must enforce current access and report the unavailable result.
- A reference uses part of the context budget. Preserve a whole readable reference or fall back to the generic marker.
