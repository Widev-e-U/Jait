## Context

The replay loader validates a saved checkpoint's first retained prompt, source prompt, session and owner. Native live compaction selects a first retained prompt from the owner-scoped journal. The coordinator inserts each accepted checkpoint as a system message. Both request fitters preserve the order of system messages and may shorten checkpoint text. The provider may convert system text to a content part to support caching.

## Design

1. Carry the confirmed first retained message ID from the replay loader and use the persisted prompt ID already selected by live native compaction. Attach review metadata only when the coordinator actually installs one of those checkpoints into history. Older omission notices and checkpoints without a verified boundary have no diagnostic reference.
2. Keep the checkpoint metadata beside the model payload. Derive its position among system messages when the coordinator adds the live work view and reminders. Adjust for the provider's base instructions. Both fitters preserve system message order across projection and retries. Derive the extent and estimated token contribution from the selected final checkpoint. Capture its final text extent before optional transport cache annotations.
3. Put the checkpoint entry alongside the existing composition diagnostics. Include the same-chat reference, the first retained message ID and the reason that older history was compacted for context. The anchor marks where exact history resumes. The request entry describes the summary that was included, alongside the retained original conversation.
4. Use the existing owner review and replay envelope. Shared streams exclude these diagnostics. Access to the original conversation remains governed by current conversation permissions and retention.

## Verification

Compare a generated checkpoint and a replayed checkpoint to the model request and the owner review. Include a resized checkpoint, a synthetic omission notice, an unverified boundary and foreign ownership. Check provider transport and shared frames for diagnostic metadata.
