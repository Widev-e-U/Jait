## Why
A detached Rust gateway survived alongside the managed service on a different port.

## What Changes
- Enforce one serving Rust gateway per Linux user in the same network namespace.
- Direct local work to reuse the managed service.

## Impact
Concurrent Linux server launches, including desktop hosts, must fail without affecting the first server.
