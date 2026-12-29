## Why

Decisions 16 and 30 require verified completion and reassessment when an approach fails to advance a task. The Rust goal instructions already tell agents that two unsuccessful completion attempts on the same local source and evidence pause automatic retries. The Rust review path records the failure, then leaves the loop running even when the next review repeats the same source and evidence.

## What Changes

- Pause automatic continuation after a second unsuccessful completion review of unchanged authorized local source and evidence.
- Preserve explicit resume, failed review details, and the requirement for an accepted review before completion.
- Preserve the existing review outcome when local source cannot be reliably compared.

## Impact

The Rust goal completion review and saved goal runtime on gateway-owned local projects.
