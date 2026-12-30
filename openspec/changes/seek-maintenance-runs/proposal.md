## Why

A maintenance history request filtered by job can scan unrelated runs in timestamp order. Large histories can tie up the database worker for a request that returns only a few rows.

## What Changes

Use a direct job predicate for nonempty job filters so SQLite can use the existing job index. Preserve the existing ordering, limit, authentication, and response fields.

## Impact

The Rust maintenance history read changes. Existing databases and callers need no migration.
