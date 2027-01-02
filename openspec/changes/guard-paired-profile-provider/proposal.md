## Why
A device may advertise a provider name even if that name is another user's private account ID. The paired fallback for saving an agent or selecting a thread provider currently cannot tell that hidden account from an unregistered capability.

## What changes
Reject a hidden registered account during paired fallback for profile saves, thread creation and thread edits. Keep signed-in ownership, active device credentials and the existing unknown-provider errors. Preserve generic capabilities on the owner's own device.
