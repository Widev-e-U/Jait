## Why

Starting `jait` for terminal chat can request browser approval for a device that already has a credential for the chosen gateway. A gateway that supports browser approval refuses this duplicate registration.

## What Changes

- Reuse the saved device pairing when opening chat with an existing account sign-in.
- Keep the separate browser-approved chat, first-time pairing and explicit re-pairing flows.

## Impact

The installed JavaScript launcher and its interactive tests change. Gateway access policy and stored credential formats stay the same.
