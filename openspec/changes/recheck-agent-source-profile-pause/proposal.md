## Why

An agent profile can pause while its connector request is pending. A refresh completed after that pause can still advance the source cursor.

## What Changes

- Recheck under the native source write transaction that an active registration belongs to an unpaused profile.
- Discard late snapshots when every profile registered for that source is paused.
