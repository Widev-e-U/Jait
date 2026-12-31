## Why

When Jait cannot load a Matrix session, the mobile menu and desktop sidebar hide Messenger. This also hides the place to sign in or reconnect.

## What Changes

- Always show Messenger in app navigation, including during startup and after disconnecting.
- Keep the user's navigation order, unread counts and the existing Matrix sign-in flow.
- Preserve the connection requirements for Email and Calendar and all checks for assistant access.

## Capabilities

### New Capabilities

- `messenger-navigation` gives users a permanent way to reach Messenger and its setup form.

## Impact

This affects the shared page registry, mobile drawer and desktop sidebar. It does not change gateway storage, credentials or message access.
