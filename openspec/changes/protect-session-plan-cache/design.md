## Context
One handler serves plan reads and actions. Only reads return the pending plan without a state transition.
## Decisions
Select the private response on the successful get branch. Compare the TypeScript cache policy using stubbed sessions and plans offline.
## Risks
Payload formats differ between gateways. Test the existing Rust body, owner checks and state transitions separately from the header comparison.
