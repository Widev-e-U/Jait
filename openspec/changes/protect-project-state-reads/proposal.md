## Why

The Rust project state route ignores the keys filter. A selective request can return private fields the caller did not request and trigger unrelated legacy layout migration. The isolated TypeScript callback selects the keys but provides no cache directive.

## What Changes

Honor the reference query contract for GET and HEAD and prevent caching of project state responses, including access failures.

## Impact

Preserve project ownership checks, writes and other project paths. Only cache policy qualifies for comparative review. Filtering restores compatibility.
