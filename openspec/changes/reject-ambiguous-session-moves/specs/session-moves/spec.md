## ADDED Requirements

### Requirement: Session moves have one destination

The Rust gateway SHALL reject repeated top-level projectId keys on authenticated POST /api/sessions/:id/move requests.

#### Scenario: Conflicting destinations

- **GIVEN** a signed-in owner submits two projectId keys, including an escaped spelling
- **WHEN** the server reads the move request
- **THEN** it SHALL return HTTP 400 and leave the stored project unchanged

#### Scenario: An unambiguous destination

- **GIVEN** a signed-in owner submits a single top-level projectId and nested projectId keys
- **WHEN** the destination is an accessible project
- **THEN** the gateway SHALL move the chat using the top-level value

#### Scenario: Unauthorized move

- **GIVEN** a different user supplies a single valid destination for another owner's chat
- **WHEN** the gateway checks the session
- **THEN** it SHALL preserve the existing ownership denial
