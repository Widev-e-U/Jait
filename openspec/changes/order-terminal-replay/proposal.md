## Why

Reconnecting clients expect buffered terminal output immediately after the subscription receipt. The first interactive viewer can instead receive a size-control notification there. The output pump can also overtake the buffered data after the stream lock is released.

## What Changes

Queue authorized replay and any saved exit before publishing a change in size control. Serialize replay with live output and retain the current access checks, replay limits, redaction and viewer arbitration.

## Impact

Only the Rust terminal subscription path changes. The WebSocket message shapes, ownership rules, remote node permissions and terminal input handling stay the same.
