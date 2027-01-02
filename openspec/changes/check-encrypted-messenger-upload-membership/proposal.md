## Why

The isolated binary attempted a media upload when the homeserver could not confirm room membership. The retired command also sent encrypted bytes before the simulated client reported a membership error. A local joined flag may outlive access to the room.

## What Changes

Require the homeserver to confirm the sending Matrix account is a joined member before preparing or uploading an encrypted attachment. Recheck the local session and room after that request. Preserve the independent membership check before sharing any room key.

## Impact

Encrypted attachments perform an additional read from the same configured homeserver. Existing owner checks, media limits, encrypted formats, transport protections, plain uploads and response shapes remain. Device lookup for a room requires a current member record for the sender.
