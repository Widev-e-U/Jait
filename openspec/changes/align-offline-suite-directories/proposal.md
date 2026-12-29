## Why

Eight Rust suites create temporary data at a different path from the directory derived from the suite name. With a read-only container root they cannot create the intended fixture directory.

## What Changes

Use an explicit directory name for these eight suites. Preserve the existing fallback for other suites and all restrictions on temporary storage.

## Impact

Only the offline matrix runner and its tests change. Production paths and network policy remain unchanged.
