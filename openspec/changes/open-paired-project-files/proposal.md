## Why

Selecting a chat in a paired terminal project calls `/api/project/open` before the file panel can list the folder. The Rust route rejects every remote path. Sending a chat message uses a different, working device connection.

## What Changes

- Let the owner open and browse a terminal project's trusted folder from an existing or new web chat.
- Use the paired terminal's scoped filesystem tools to verify the folder, list entries, inspect metadata and read text.
- Keep chat usable when the device or its folder is unavailable. Avoid repeated generic warnings and prevent a failed read from retrying on the gateway.

## Impact

The Rust project routes, the web project panel and their tests change. Existing local projects keep their behavior. Remote mutation, download, binary preview and search are outside this read-only change.
