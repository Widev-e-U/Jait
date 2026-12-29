## Why

Decisions 22 and 38 require a decision's resolution to reach authorized devices as they reconnect. The Rust session-wait subscription reads a snapshot before awaiting session ownership. A live update can clear the wait during the lookup, then the older snapshot can restore it in the client. A live update for a newly blocked chat can also be lost when the client replaces its list.

## What Changes

- Publish the current session-wait snapshot in the same order as live updates.
- Check every included session and keep publication tied to the original authenticated socket.
- Keep the existing wait details and WebSocket message shapes.
