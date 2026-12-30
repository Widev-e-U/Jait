## Why
A message context snapshot can reveal private session details. Successful reads currently allow storage by caches.

## What Changes
Apply the existing history cache policy to successful message context reads.

## Impact
Only the Rust context response header changes. Authentication, ownership and JSON remain unchanged.
