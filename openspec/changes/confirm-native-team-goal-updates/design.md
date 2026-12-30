## Runtime boundary

The mounted team tool runs each operation in an immediate transaction. It resolves the sender against the current owner and room, applies goal and milestone policies, and compares the saved room with the requested result before committing. A storage error or a mismatch returns through the existing private failure path. Milestone follow-up records and notifications share that transaction.

## Verification

Exercise the mounted tool with an authorized coordinator and a database fixture that counts a write and keeps the previous goal or milestone. Compare the stored room and follow-up records before and after the attempt. Remove the fixture fault and verify the authorized retry. Exercise a foreign room and stale goal revision through the current authorization and version checks.
