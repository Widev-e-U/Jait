## Why

Decisions 22 and 38 require pending questions to reflect the same answer across authorized surfaces. The WebSocket gateway reads pending questions before awaiting session ownership. A live answer can reach the outbound queue during that wait, followed by a snapshot that still includes the answered question. The web client replaces its pending list from each snapshot, so the stale entry can reappear after reconnect.

## What Changes

- Publish the current owner-scoped pending question list after checking the relevant session ownership.
- Preserve the order between live question events and the reconnect snapshot.
- Keep the existing question event and snapshot formats and delivery permission checks.
