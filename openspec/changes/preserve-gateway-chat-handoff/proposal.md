## Why
Replacing the local service override can downgrade Rust. Interrupted TypeScript requests are invisible to the Rust restart queue.

## What Changes
Keep the verified Rust switch configuration across TypeScript updates and transfer eligible interrupted requests during exclusive history import.

## Impact
Local activation and rollback, offline import and native chat recovery. No live cutover.
