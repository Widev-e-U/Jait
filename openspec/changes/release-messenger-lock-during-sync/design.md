## Decision

Separate fetching a sync payload from interpreting it. Capture the connection generation, membership revision and applied sync count. Check that the session is current before requesting data, then reacquire command ownership and check all three values before opening the current device store. Only a current response may drive key work. Continue to serialize device and room changes with owner commands and check the same snapshot at the final merge.

Use the same fetch and interpretation functions for the existing login path. Keep the existing network and error behavior. The owner lock must never cover waiting for the background sync response. Keep the mutex protecting the session map out of all awaits.

## Compatibility and evidence

The disconnected TypeScript replay invoked the retired connection methods with a fake client. A late same-session update restored a departed room. A different connection generation already rejected the callback. Rust must preserve this latter behavior and also reject outdated membership. The mapped binary case must show a successful leave before releasing the stale sync, preserve all original checks for inaccessible content and membership, and accept a later legitimate rejoin. Add isolated regressions for connection replacement and stale key work. No broader parity claim follows from these checks.
