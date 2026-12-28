## Context
Only one Rust server may run.
## Decisions
Move the Rust canary into detached activation for explicit restarts. Stop only the verified original service. Restore service on failure before publication. Keep the existing latest-only activation recovery after publication.
