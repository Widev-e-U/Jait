## Why
A write before the first file-stat sample can be missed forever.
## What Changes
Keep a stable watcher and reconcile once after subscription.
## Impact
Only the configured project file is observed.
