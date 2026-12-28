## Why

Finishing a background command can leave a chat's stream statistics one event behind. Reopening that chat then parses the entire stream even for five messages. Multiple sessions watching the same project also duplicate directory scans.

## What Changes

- Keep stream statistics consistent with terminal results and repair old gaps on demand.
- Share project watches within equivalent permissions and reduce periodic scans on Linux.
- Fix model history loading when profile briefings are present and avoid duplicating imported briefings.
- Preserve chat contents, history limits, session isolation and filesystem notifications.

## Impact

Rust gateway history reads, terminal result writes and filesystem watch workers. No API or production schema changes.
