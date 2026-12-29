## Why

When a node connects while Settings is loading providers, the device picker can keep showing only Gateway. The node notification reuses the pending response even though that request may have sampled the device list before registration. A manual refresh then finds the missing device.

## What Changes

- Recheck the signed-in user's provider list when devices register, disconnect or reconnect.
- Combine changes during one request into one follow-up read without forcing another gateway CLI probe.
- Keep device eligibility and account creation tied to the provider response.

## Impact

The web provider store and its node event handling change. No settings, permissions, credentials or gateway contracts change.
