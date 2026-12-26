## Context
Chat forks already serialize live snapshots alongside writes. Worker activity and message tool cards persist across reconnects.

## Goals / Non-Goals
Reuse those records and support local review. Do not copy external project code or grant extra execution authority.

## Decisions
Use an independent question session instead of injecting a steering message. Only use providers where tool isolation is enforceable. Restrict snapshots to owned records. Derive checkpoints from saved activity instead of racing another model call at shutdown. Preserve failed, pending and unknown results separately. Add bounded numeric request diagnostics without storing extra prompts. Compare material finding data instead of changing timestamps. Use a portable JSON package with SHA-256 digests and offline verification. Hashes cannot establish authorship.

## Risks / Trade-offs
Retention can remove evidence. Surface missing data and partial provider visibility. Reports can include sensitive output so require a deliberate export. Prefer additive storage and APIs with no destructive migration. Older clients ignore extra fields. Roll back by reverting the readers and writers together.
