## Context

Both native request sizing passes can remove tool exchanges or shorten their results. The coordinator already carries a source identity keyed by the unique native tool call ID, matched to a saved message in the current chat. The native model builds diagnostics after the second sizing pass. The run review only reads recent diagnostics for the current session owner. The shared stream uses a separate allowlist of conversational events.

## Design

1. Preserve the length in UTF-16 code units of the original model-facing tool result with its trusted saved identity. Compute the length before the result is resized, using the same serialized representation as the request history. Both sizing passes already use UTF-16 to bound shortened result text. Use the trusted original length to distinguish a shortened result from a complete one. Content that resembles a shortening marker carries no authority.
2. Build the per-result review from the final request body. Include only tool messages still present with a trusted source in the current chat. Record the saved message and call identifiers, whether the text was shortened for context, and its estimated token contribution. Identify its role as a retained response paired with a tool call. Use the existing limit for large-result diagnostics to bound the number of source entries per request, and indicate when the list is incomplete. Keep text, tool arguments and private reasoning out of the diagnostics.
3. Preserve the existing review and replay ownership rules and suppress these diagnostics on the shared stream. An original result link uses the existing exact trace lookup with its current owner and worker session checks. A link can outlive the original retained content, in which case lookup reports the result unavailable.
4. Keep source fields in gateway diagnostics. The provider receives only the ordinary projected message plus any existing in-text excerpt reference. Each diagnostic describes a prepared request attempt. A provider may reject that attempt and a resized retry can have a different source list.

## Verification

Run the native provider with a held tool result, with a tighter window that shortens a result and with a window that removes an earlier exchange. Compare the diagnostics and the actual outgoing requests. Check exact retained trace retrieval, unknown and forged references, bounded diagnostics, foreign ownership and shared stream redaction.
