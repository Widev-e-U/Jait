## ADDED Requirements

### Requirement: Preserve independent Plan Run progress after a task-local interruption

The Rust gateway SHALL keep eligible independent work moving in an unpaused Plan Run after an attempt is interrupted. It SHALL preserve the interrupted attempt for explicit owner inspection and honor run-wide pauses, dependency state and scheduler limits.

#### Scenario: An active saved worker is paused

- **GIVEN** a Plan Run contains the worker's task, a dependent task and a separate ready task
- **WHEN** the worker's attempt becomes interrupted and no other attempt is active
- **THEN** the gateway can claim the separate ready task under the existing authorization and resource limits
- **AND** the interrupted attempt still needs owner inspection and the dependent task remains pending

#### Scenario: A persisted ready task has an unmet prerequisite

- **WHEN** a queued candidate's required task is missing or is no longer passed in the same run
- **THEN** the gateway skips that candidate without creating an attempt and can claim another eligible candidate

#### Scenario: The run itself is paused or awaiting restart review

- **WHEN** the gateway processes ready work for a run that the owner halted or that restart recovery paused
- **THEN** no attempt starts until the existing owner resume checks succeed

#### Scenario: An interrupted run shares a full dispatch queue

- **WHEN** an unpaused interrupted run still has ready tasks
- **THEN** it counts toward the existing dispatch limits
- **AND** resuming it does not reserve a second dispatch slot
