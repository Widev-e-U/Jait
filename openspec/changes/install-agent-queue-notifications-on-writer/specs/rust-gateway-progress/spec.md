## ADDED Requirements

### Requirement: Register agent queue notifications through the database worker

The gateway SHALL register the update callback through the existing mutable worker operation without passing a connection to a background task.

#### Scenario: An agent review loop starts

- **WHEN** the loop requests queue notifications
- **THEN** the worker supplies the writer for callback installation and only notification handles enter the callback
- **AND** queued work remains governed by stored deadlines and authorization

#### Scenario: The gateway is built for isolated verification

- **WHEN** the gateway compiles with the configured SQLite binding
- **THEN** registration uses a mutable borrow without changing scheduling logic or lowering the verification requirements
