## ADDED Requirements

### Requirement: Scope reconnect snapshots to their stored question owner

The authenticated pending-question snapshot SHALL include only questions that belong to its recipient and pass session access checks.

#### Scenario: An accessible session has an internal question

- **WHEN** a signed-in session owner requests a snapshot containing a pending owned question and a pending question without a stored owner
- **THEN** the snapshot contains the owned identity
- **AND** the internal question remains pending and can still be resolved within the service
