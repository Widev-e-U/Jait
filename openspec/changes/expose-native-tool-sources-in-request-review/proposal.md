## Why

Decision 12 calls for inspecting the sources used in a request and for distinguishing an excerpt from a complete result. Native request diagnostics show groups of bytes and the names of large tool results. The owner cannot tell which saved attempt contributed to a specific request, whether it was shortened, or whether a particular result was dropped before submission.

## What Changes

- Include bounded references to retained native tool attempts that contribute to a projected request available in the existing owner review.
- Record whether each result was included in full or shortened for the context budget, with an estimated contribution.
- Use current trace authorization to inspect each original result. Keep the existing shared conversation stream and provider request free of the diagnostic fields.

## Capabilities

### New Capabilities

- `native-tool-request-review`: Show an authorized owner which retained native tool results contributed to a request attempt.

### Modified Capabilities

## Impact

Affects native request diagnostics, event replay and the owner review endpoint. This change covers retained native tool results. Checkpoint sources and retrieval selection have separate evidence paths.
