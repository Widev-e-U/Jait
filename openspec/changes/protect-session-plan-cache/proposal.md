## Why
A pending session plan can contain tool arguments. A successful read should not leave a cached copy.
## What Changes
Apply the existing private history response helper to pending plan reads.
## Impact
Keep the Rust payload, error handling and execute and reject operations unchanged.
