## Why

A long chat eventually stops accepting messages because the Rust gateway charges every stored stream frame and model event against a lifetime quota. Refreshing or retrying cannot free that quota.

## What Changes

Allow existing and new conversations to continue on the same session ID. Keep the durable log intact, read transcript pages from projected messages and limit the working context sent to the model. Preserve ownership, turn recovery, tool ordering, and individual record limits.

## Impact

Rust chat storage, transcript projection, turn preparation and tests. No data migration or web protocol change. This supports the history preservation and continuity principles in the Jait Bible.
