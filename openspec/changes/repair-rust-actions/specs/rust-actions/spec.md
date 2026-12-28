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

### Requirement: Translated chat branches
Rust tests SHALL require the comparisons reached by each chat variant.

#### Scenario: Completion alerts
- **WHEN** a regular or failed chat returns after its alert
- **THEN** the test requires its alert checks and reserves agent summary checks for direct chats

#### Scenario: Paused build
- **WHEN** a loop pauses before the command finishes
- **THEN** the test requires pause checks and reserves continuation checks for unpaused loops

### Requirement: Migration recovery
The corpus SHALL include every numbered migration.

#### Scenario: Upgrade to agent responsibilities
- **WHEN** a database at any supported prefix upgrades through version 100
- **THEN** its schema matches the canonical database and its original snapshot can be restored
