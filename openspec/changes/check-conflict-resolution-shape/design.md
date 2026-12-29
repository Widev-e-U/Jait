## Approach

Send the same JSON list with one valid side to both routes. Verify the unauthenticated and non-owner responses independently. Count TypeScript service calls, and check the Rust error body before preview or approval. Keep the existing valid preview and selected branch checks.

## Risks

A simulated service call cannot establish that the TypeScript gateway changed a branch. Limit the comparison to dispatch. Require the exact offline binary and matching reviewed source before recording a matrix advantage.
