## ADDED Requirements

### Requirement: Session sharing requires one explicit choice

The Rust gateway SHALL reject repeated top-level sharedWithProject fields on PATCH /api/sessions/:id/share without changing the saved visibility.

#### Scenario: An ambiguous grant

- **GIVEN** a private session in an active project
- **WHEN** its owner supplies two sharedWithProject keys, even with identical values
- **THEN** the gateway SHALL return HTTP 400 and the member SHALL still receive HTTP 404 for the session

#### Scenario: An ambiguous revocation

- **GIVEN** a session shared with project members
- **WHEN** its owner supplies two conflicting sharing keys with an escaped spelling of one key
- **THEN** the gateway SHALL return HTTP 400 and leave the session shared

#### Scenario: The owner makes one decision

- **WHEN** an authorized owner submits a single top-level boolean with another sharing field inside metadata
- **THEN** the gateway SHALL apply the top-level value and retain the existing success response

#### Scenario: A member attempts to share

- **WHEN** a project member other than the session owner requests sharing
- **THEN** the gateway SHALL preserve the existing HTTP 404 denial
