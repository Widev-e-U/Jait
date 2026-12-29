## Context

`AttentionService::raise` records a receipt and schedules a future that sends an attention notification. `clear` marks the receipt read before dispatching its own future. The two futures can run in either order. The mobile sender can also wait for push credentials before beginning a send.

## Decisions

1. Reuse the owner-scoped receipt ledger. An active external receipt authorizes a queued attention raise to proceed. A read, expired, missing or unavailable receipt withholds the send. Keep the receipt read beside the final transport call so device listing and credential acquisition cannot preserve stale authority.
2. Apply this guard to the mounted attention sink. Keep ordinary chat notifications, alarms, mobile clear messages and the user's explicit push test on their existing paths.
3. Independently check the item's expiry before transport. Preserve the existing request ID, link, payload and device ownership check for an active notice. Resolution, dismissal and transport outcomes keep their existing meanings.

## Verification

Capture transport calls with controlled credentials and registered test devices. Hold a real attention raise until its receipt is read, and verify that the queued raise sends nothing while the clear still goes to its intended devices. Also check a live receipt and a receipt under a different owner. Inspect the gap between the last check and network dispatch. The mobile provider owns any request already handed to it.
