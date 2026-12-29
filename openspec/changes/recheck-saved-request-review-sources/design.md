## Context

The [owner review](../../../packages/gateway-rust/src/routes/chat_supervision.rs) returns recorded request composition from an owner-scoped stream. Each [checkpoint diagnostic](../../../packages/gateway-rust/src/runtime/chat_settings.rs) identifies a first retained user message. The [exact attempt lookup](../../../packages/gateway-rust/src/services/chat_traces.rs) resolves a tool call against the currently retained message. The request review currently trusts those historical references without checking that the individual originals still exist.

## Design

1. Read the bounded owner review and its reference checks in one database read snapshot. Bind each reference to the requested chat and the current owner. Treat missing, malformed and cross-chat references as unavailable.
2. Check that the retained checkpoint message still exists in the same chat with the user role. Validate tool sources with the same exact attempt eligibility used by the trace lookup. Reuse source checks within one review response when repeated request attempts reference the same original.
3. When the original is unavailable, return the selection reason, estimate and shortening indicator with an availability status. Omit the unavailable reference from that response. Historical request usage stays available in review. This change governs the owner review endpoint.

## Verification

Record both source types on a request, verify owner review can link to their available originals, then remove a transcript row or an individual call and check the same historical review. Cover mismatched chat identifiers, foreign accounts and repeated references. Compare the estimate and request totals before and after the edit.

Strict OpenSpec validation passed in execution `79c5a327-5595-44b4-94b7-a445d2899889`.
