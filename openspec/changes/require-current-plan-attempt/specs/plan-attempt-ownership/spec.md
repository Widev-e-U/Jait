## ADDED Requirements

### Requirement: Require a current Plan Run attempt for work and settlement

The Rust gateway SHALL admit native Plan Run work and settle its result only for the matching owner, active run, running task and running attempt. It SHALL preserve a stopped or superseded attempt and commit task and attempt outcomes together.

#### Scenario: An attempt is no longer current

- **WHEN** a delayed worker reaches an execution check or settlement after its attempt stopped, disappeared or was superseded
- **THEN** deny further work and discard its result without changing the saved task, history or dependent tasks
- **AND** emit no successful settlement update

#### Scenario: Another owner holds the run

- **WHEN** the worker's owner differs from the saved run owner
- **THEN** refuse execution and settlement without altering the current owner's task or attempt

#### Scenario: Saving history is skipped

- **WHEN** a current result would change the task but the matching attempt update affects no rows
- **THEN** roll back the task change and leave downstream work pending

#### Scenario: The claim is current

- **WHEN** a matching running worker returns
- **THEN** keep normal success and failure handling and the existing interruption behavior for halted, paused or invalidated work
- **AND** reject duplicate settlement
