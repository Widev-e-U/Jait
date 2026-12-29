## Why

Decision 12 requires request review to link to originals within current access and retention limits. The owner review currently returns checkpoint and tool source identifiers from historical request records. A transcript edit or deletion can remove the original while the request record still names it.

## What Changes

- Recheck each historic source reference when returning the owner request review.
- Keep the estimate and selection reason when an original is unavailable and mark the source as unavailable without returning its reference.
- Use current chat ownership, the checkpoint's user message anchor and the exact retained tool attempt to establish that an original can still be inspected.

## Capabilities

### New Capabilities

- `saved-request-review-source-access`: Check saved request review links against the originals that are currently available.

### Modified Capabilities

## Impact

Affects the Rust gateway's owner review for saved native requests. Aggregate request diagnostics retain their existing fields. The source availability check reads current transcript state.
