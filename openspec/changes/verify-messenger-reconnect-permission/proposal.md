## Why

The isolated Messenger scenario disconnects an account, signs in again and later expects an assistant grant after restarting the gateway. The only grant preceded sign-out. Restoring it across sign-out would give the assistant access without the new session's consent.

## What Changes

Exercise sign-out and process restart as distinct events. Verify that sign-out clears the grant, a delayed sync cannot restore it, and only the authenticated owner can opt the replacement session back in. Keep the existing positive restart assertion.

## Impact

Only the offline Rust binary scenario changes. The live gateway, default permissions, session format, API and existing assertions stay intact.
