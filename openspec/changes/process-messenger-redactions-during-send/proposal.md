## Why

The isolated Messenger binary waits for a redaction that cannot arrive until an outgoing send finishes. The homeserver can deliver redactions before acknowledging a send. In the disconnected reference a late edit was appended to the event cache after either the edit or its original had been redacted.

## What Changes

Keep owner commands in order while allowing sync to process a response during the remote wait for a text send or edit. Recheck the session, room and edit target before storing any local copy. Preserve the server's acknowledgement of delivery.

## Impact

Only Messenger send and edit ordering and the local event cache change. No new transport, owner access, credentials, persistence format or permissions.
