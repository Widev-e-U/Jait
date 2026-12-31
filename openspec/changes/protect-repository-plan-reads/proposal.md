## Why
Saved automation plans contain private project tasks. Cached reads can outlive access.

## What Changes
Prevent storage of repository plan lists and single plan reads, including denials.

## Impact
Only the Rust plan handler and isolated regression change. Keep response bodies, permissions and mutations intact.

Route implicit HEAD requests through the same read branches as GET to prevent unintended writes.
