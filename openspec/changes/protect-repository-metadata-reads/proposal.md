## Why
Repository paths and strategies can outlive access in caches. HEAD currently enters write validation.

## What Changes
Forbid storage on repository list and strategy reads and handle HEAD without writes or automatic assignment.

## Impact
Keep owner checks, GET synchronization, existing mutation behavior and migration gates intact.
