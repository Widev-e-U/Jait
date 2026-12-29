## Why

Decision 31 requires the gateway to distinguish pending steering from delivered guidance. The Rust chat route acknowledges a successfully queued steer as deferred. When the turn ends before the provider starts handling the steer, the pending item can lose its receiver without a corresponding outcome for the owning client.

## What Changes

- Report accepted steering IDs that the ending turn definitively did not hand off.
- Send the outcome in the owning turn’s stream before its terminal frame so authorized replay can recover it.
- Preserve explicit queue, stop and send, and delivery receipt behavior.

## Impact

- Rust chat steering admission and native and ACP delivery.
- The authenticated chat stream and its replay contract receive a steering outcome event.
