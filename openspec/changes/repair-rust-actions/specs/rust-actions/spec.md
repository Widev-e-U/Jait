## ADDED Requirements
### Requirement: Rust migration readiness
The gateway SHALL compile synthetic turns without adding a terminal override.

#### Scenario: Resume question
- **WHEN** the server constructs a synthetic resume request
- **THEN** it retains the saved selection without a new terminal override

### Requirement: Trace contract compatibility
The Rust tool SHALL use the same owner-scoped trace lookup and missing-resource messages as the reference gateway.

#### Scenario: An owner selects a thread ID
- **WHEN** a caller supplies a thread ID without a matching chat
- **THEN** the gateway returns only a thread visible to the caller and honors the thread inclusion option
