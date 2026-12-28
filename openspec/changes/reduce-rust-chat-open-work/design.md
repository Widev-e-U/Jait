## Chat history

Update the stream statistics in the same transaction that records a terminal result. Advance a current position for a standalone result and account for an inline notice as a stream event. Never mark outdated statistics current without checking the intervening data. Repair old gaps once when needed, with a consistent database snapshot, bounded validation and an unchanged fast path for current histories. Preserve access checks, replay order, rollback handling and error responses.

## Profile briefings

Bind the session identifier to the briefing query. A briefing can be written at the same log position as a gateway handoff. Exclude only the exact messages already registered for the current owner's imported transcript so new briefings at that position still replay. Use the same selection for history limits.

## Project watches

Group only subscriptions with the same owner, project root and equivalent filesystem access. Preserve bounded admission. Validate the live registration and permission of each recipient and use its own session and surface identifiers. Remove obsolete subscriptions and release the worker when the last one goes away. Keep native events, structural changes and loss recovery responsive. On Linux, perform a full scan every 30 seconds while idle. Keep the two-second polling interval on systems without inotify. Each subscription retains its own one-hour lease and counts against the 32-subscription limit.

## Verification

Run the focused Rust history and watcher tests, verify affected code formatting and validate this change. Check the same long-chat case with a standalone terminal result and compare subsequent reads with the existing baseline.
