## Why

Two offline checks try to run their test commands from writable directories where execution is disabled. A third starts an unused gateway that occupies the one server slot before the reconnect test starts its subject.

## What Changes

Supply the two original command scripts through checked, read-only mounts for just the tests that need them. Give the reconnect fixture a private home without launching a helper gateway.

## Impact

Only the offline test setup changes. Preserve all assertions, existing coverage checks, the production server guard and the offline container restrictions. Fixture repairs earn no comparative credit.

The worktree test also needs Git after the gateway clears its environment. The terminal test needs the actual terminal size because the image's stty uses initial environment values even after a resize. Retain the same owner controls and dimensions.

Use the read-only chat mode that advertises file.list in the stream fixture. Keep the tool, message, deletion and foreign-account assertions. The default mode does not offer that tool directly.
