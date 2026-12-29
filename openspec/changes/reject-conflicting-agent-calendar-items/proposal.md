## Why

Calendar responsibility snapshots can contain conflicting copies of the same event. Scheduling work from that snapshot makes the outcome depend on provider response order.

## What Changes

Reject a calendar snapshot containing conflicting copies of an eligible event ID. Preserve the previous cursor so a subsequent complete snapshot can recover.

## Impact

The calendar responsibility source changes. The existing source selection, account checks and provider request bounds still apply.
