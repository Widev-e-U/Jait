## Context
The provider emits tool.approval-required. The owner sees consent.required on the socket and approval_required in the stream.

## Decisions
Use the existing supervised local fixture. Establish both socket connections before the turn. Inspect the other account through an acknowledged subscription after the decision. Check that the other account cannot decide and that the owner can decide exactly once. Do not expose a new raw provider broadcast.

## Risks
An idle socket can give a false pass. Require an authenticated response on the same connection after the protected operation.
