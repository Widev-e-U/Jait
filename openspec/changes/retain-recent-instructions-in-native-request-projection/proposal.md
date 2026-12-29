## Why

Decision 12 protects the user's latest correction when the gateway reduces context. The native gateway can retain that correction in a saved checkpoint and then drop it from the request sent to the model. This can happen when the current request is substantive or when the provider rejects the original request size.

## What Changes

- Carry the most recent preceding source-backed prompt through the existing native model budget checks and size retries.
- Keep the admitted current prompt and the preceding instruction in their original order and roles. Use existing evidence and schema reductions to make room.
- Report the existing capacity error when the protected instructions cannot fit.

## Capabilities

### New Capabilities

- `native-request-instructions`: Retain recent source-backed user instructions when projecting a native chat request.

### Modified Capabilities

## Impact

Affects ephemeral request assembly in gateway-owned native chats. It uses already authorized replay data and applies the same model selection, secret-handling and evidence access controls. The owned transcript and the saved checkpoint format stay under their existing contracts.
