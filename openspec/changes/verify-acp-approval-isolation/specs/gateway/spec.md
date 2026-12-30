## ADDED Requirements

### Requirement: Isolate supervised provider approvals
The gateway SHALL deliver a supervised provider approval to its owner and accept only one authorized decision.

#### Scenario: Another account observes the turn
- **WHEN** a provider requests approval with two authenticated accounts connected
- **THEN** the owner receives a consent request correlated with the streamed approval
- **AND** the other account receives no approval details and cannot consume the request

#### Scenario: A decision is repeated
- **WHEN** the owner repeats an accepted decision
- **THEN** the gateway rejects reuse of that request
