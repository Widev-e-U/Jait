## Why

The gateway inventory report accepts a Cargo suite heading copied into a failing test's output. A missing binary can appear to have passed.

## What Changes

Keep captured failure text out of the inventory parser, including nested headings and success summaries. Preserve results from completed suites and all existing checks.

## Impact

Only the local Cargo report and its tests change. No interface, inventory, review, service or rollout changes.
