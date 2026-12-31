## Why
Standard Matrix key deliveries are ignored and cached messages stay locked.
## What Changes
Accept authenticated Olm key deliveries and retry pending events on sync.
## Impact
Rust Messenger storage and sync. Preserve the active identity and existing sessions.
