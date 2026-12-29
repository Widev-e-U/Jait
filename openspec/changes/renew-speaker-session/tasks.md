## Implementation
- [x] Separate session upkeep from box and socket lifetimes.
- [x] Serialize renewal and distinguish temporary failures from lost access.
- [x] Rotate the voice connection safely between turns.
- [x] Add owner-approved replacement for expired local speaker sessions.

## Verification
- [x] Reproduce failures and test recovery, concurrency, expiry and account boundaries.
- [x] Run the bridge suite and validate the change strictly.
- [x] Check the installed bridge and record the actual gateway and playback result.
- [x] Verify discovery of the recovery action through account settings.
- [x] Test rejection, approval, file changes and the normal expiry boundary.
