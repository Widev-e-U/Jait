## Why

Combining incomplete and complete browser journeys lowers the reported call
count and can make a benchmark appear faster than a completed journey.

## What Changes

- Add a test-only Rust comparison for the total and per-tool timing summaries.
- Validate each sampled journey against its expected sequence before reporting.
