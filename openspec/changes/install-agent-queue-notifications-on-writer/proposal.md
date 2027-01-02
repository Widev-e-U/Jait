## Why

The shared agent queue installs an SQLite update callback. The Rust database binding requires a mutable connection for installation. The existing immutable call fails compilation before isolated gateway tests can run.

## What Changes

Use the database worker's existing mutable operation to install the callback. Keep the notification policy, scheduling decisions and database ownership unchanged.

## Impact

Only registration needs mutable access. The fix adds no query, writable handle, new task, external service or deployment step.
