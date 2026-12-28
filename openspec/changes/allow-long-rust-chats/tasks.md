## 1. Storage and replay
- [x] 1.1 Remove cumulative quotas while retaining per-record validation and turn recovery.
- [x] 1.2 Rebuild projections in turn order and preserve paged transcript reads.
- [x] 1.3 Keep the provider context bounded and preserve tool validation.

## 2. Verification
- [x] 2.1 Exercise previously full sessions, fresh and stale statistics, replay and restart.
- [x] 2.2 Verify safety checks and validate the specification.

## Verification

Run the focused checks from the repository root.

```sh
node packages/gateway-rust/run.mjs test --lib -- runtime::chat_ routes::chat_events --test-threads=2
openspec validate allow-long-rust-chats --strict
```

The HTTP fixture seeds the old stream cutoff and a message history larger than
the remaining request budget. It verifies two successful sends on the same
session and reads the saved messages. Storage tests also exercise both byte
cutoffs, stale statistics, full transcript repair and reopening a file-backed
database. Replay tests cover omitted tool IDs, incomplete calls, checkpoints
and per-record validation.
