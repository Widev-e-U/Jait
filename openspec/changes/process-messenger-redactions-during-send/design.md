## Decision

Use an owner command queue and a separate lock for state shared with sync. Always enter the queue before acquiring the state lock. Sync only needs the state lock. Ordinary commands, including assistant operations, hold both. After preparing a text send or edit and completing all device work, keep the command turn and release the state lock for the HTTP exchange. Reacquire it before checking and updating the live room. Neither lock is persisted.

Confirm the original session, membership revision, joined status, room encryption and edit target. Ignore a redacted or already stored event. The remote acknowledgement is still returned so a caller has no reason to repeat a delivered send. A cancelled request must release its turn. The current GET path, auth checks and key protection remain in force.

## Evidence

Use a fake client to hold send and edit responses while the retired callback receives a redaction. Inspect the event cache separately from what a client can see. Keep the binary's existing redaction barrier, timeouts and event payload assertions. Check that regular commands remain serialized and that deleted content is not cached after a late response.
