## Why

Decisions 12 and 30 require context changes to preserve the user's current direction and recoverable evidence. Native chat compaction can put the immediately preceding user turn into the summarized prefix. If the summary omits a recent correction, replay begins after its original wording even when the previous turn could fit.

## What Changes

- Limit durable native chat compaction to prompt boundaries that retain the immediately preceding source-backed user turn.
- Check the retained turn and current prompt against the active model's existing checkpoint limits. Keep the existing request admission path available when a checkpoint cannot safely fit.
- Preserve the original records and reuse the owner-scoped checkpoint and prompt anchors for replay.

## Capabilities

### New Capabilities

- `native-chat-checkpoint-recency`: Preserve the most recent prior instruction in durable native checkpoints.

### Modified Capabilities

## Impact

Affects native chat checkpoint generation and replay. Existing checkpoints remain readable. Context controls, owner access and provider-specific history paths stay under their existing contracts.
