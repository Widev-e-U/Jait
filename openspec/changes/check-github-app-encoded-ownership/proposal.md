## Why

GitHub App routes now share a URL decoder. Existing ownership tests use plain agent IDs, so a change to decoding could silently alter which connection a caller can read.

## What Changes

Exercise encoded and twice-encoded agent IDs in the isolated gateway fixture. Track the shared decoder in the cache comparisons.
