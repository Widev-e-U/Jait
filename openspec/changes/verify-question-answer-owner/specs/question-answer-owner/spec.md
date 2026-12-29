## ADDED Requirements

### Requirement: Compare authenticated answers to unowned questions

The isolated HTTP comparison SHALL verify the public submit route's response and state when an authenticated caller attempts to answer an unowned pending question.

#### Scenario: An authenticated caller submits a valid answer to an unowned request

- **WHEN** the caller submits a schema-valid answer to a pending question with no stored owner
- **THEN** Rust refuses the submission and leaves the request pending without resolving the result or emitting a resolution event
- **AND** the TypeScript reference accepts the answer and records the result and resolution event
