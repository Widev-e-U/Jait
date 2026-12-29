## Why

Decision 12 calls for showing which summary went into a model request and relating it to the original conversation. Native chat already compacts earlier messages against a verified history boundary. Its request review counts the summary alongside other dynamic instructions, so an owner cannot distinguish its contribution or locate its boundary in the original conversation.

## What Changes

- Show when a prepared native request uses a validated conversation checkpoint and why it was included.
- Identify the chat and the first retained message that marks where verbatim history resumes, with the checkpoint's estimated token contribution.
- Use current request content to show when additional sizing shortened the summary again.

## Capabilities

### New Capabilities

- `native-checkpoint-request-review`: Show an authorized owner the history checkpoint and boundary used in a request attempt.

### Modified Capabilities

## Impact

Affects native chat request diagnostics and owner review. The verified transcript and its current access checks are the source for inspecting the original messages around the boundary.
