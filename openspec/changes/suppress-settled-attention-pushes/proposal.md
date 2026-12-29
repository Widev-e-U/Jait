## Why

A pending question or approval can be resolved while a phone or watch notification is still queued in the gateway. The attention registry clears the notice and records a read receipt, but the mobile push sender can still begin sending the earlier notification.

## What Changes

- Recheck the current owner-scoped notification receipt immediately before handing each queued question or approval notification to mobile push.
- Suppress queued raises after resolution, dismissal or expiry. Keep authenticated request resolution and mobile clear messages on their current paths.

## Impact

This implements a gateway part of decision 22 and [proactive communication](../define-rust-gateway-product/specs/proactive-communication/spec.md). It affects queued mobile question and consent notifications. The push provider may still deliver a notification already sent before the decision. Any response to that notice remains subject to the existing ownership and pending-decision checks.
