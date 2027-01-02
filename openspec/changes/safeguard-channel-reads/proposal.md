## Why

Channel lists and status replies can carry a pairing link, QR data and configuration. The setup page also displays a QR code. The channel router accepts HEAD for GET routes but dispatches only GET in its read branches. Signed-in HEAD requests can reach an unreachable branch.

## What Changes

Send GET and HEAD through the same authenticated channel reads. Prevent storage of the three read responses including errors. Exercise the routes with a fake connector and retain credential redaction and the existing actions.

## Impact

The settings client continues to receive the same JSON and statuses. The change is limited to Rust gateway reads. The authorization policy, write routes, webhook, broadcasts and connector behavior are unchanged.
