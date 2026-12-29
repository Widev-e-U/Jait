## ADDED Requirements

### Requirement: Durable interrupted attempt across gateway restarts

The native Plan Run crash fixture SHALL check that repeated restarts preserve
the recorded interrupted attempt until an explicit owner decision.

#### Scenario: Restart twice before owner review

- **WHEN** an in-flight worker is interrupted, the gateway restarts twice and the owner requests resumption without a decision
- **THEN** the gateway rejects resumption and the same interrupted attempt is visible to the owner
- **AND** the existing owner retry proceeds only after an explicit decision
