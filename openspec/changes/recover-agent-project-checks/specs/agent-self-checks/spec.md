## ADDED Requirements
### Requirement: Safe project continuation
The scheduler SHALL distinguish gateway restart from a stop and retain authorized project access without expanding existing grants.
#### Scenario: Assigned worker interrupted by restart
- **WHEN** the current assignment has a confirmed gateway restart and no stop or pending recovery
- **THEN** the worker may verify progress before taking a remaining authorized step with its existing project permissions
#### Scenario: Explicit stop
- **WHEN** a delivery is cancelled
- **THEN** the check cannot restart it
### Requirement: Visible scheduler outcomes
Agents SHALL show recent check times, triggers and outcomes without exposing private evidence.
#### Scenario: No runnable work
- **WHEN** a scheduled check waits or skips work
- **THEN** the owner can see the outcome in the agent Runs panel even without a new thread
