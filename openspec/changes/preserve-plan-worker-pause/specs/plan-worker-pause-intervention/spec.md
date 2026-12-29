## ADDED Requirements

### Requirement: Preserve a profile pause for its active native Plan Run attempts

When an authorized profile save pauses a saved worker, the Rust gateway SHALL commit the interruption of that worker's current native Plan Run attempts under the same owner. Restoring the profile SHALL leave interrupted attempts subject to explicit inspection and retry.

#### Scenario: An active worker returns a result after a pause and resume

- **GIVEN** an active native attempt is assigned to the saved worker
- **WHEN** the owner pauses the worker and later restores the original profile before that attempt returns
- **THEN** the gateway records the original attempt as interrupted and refuses to advance the task from its late result
- **AND** tasks depending on it still wait, while eligible independent work continues under the existing resource limits
- **AND** the existing attempt history and recorded workspace remain available for owner inspection

#### Scenario: A profile update is outside the caller's authority or cannot commit

- **WHEN** a caller lacks authority to edit the profile or the pause transaction fails
- **THEN** neither the profile change nor any Plan Run interruption is committed
- **AND** other owners' attempts and attempts assigned to a different profile are unaffected

#### Scenario: The profile is edited without pausing it

- **WHEN** an authorized caller saves an active profile without setting it to paused
- **THEN** the gateway applies the existing worker eligibility checks and leaves the explicit pause intervention unused

#### Scenario: An idle scheduler has ready work for a paused profile

- **GIVEN** a task is ready and has never been interrupted, and the worker is waiting for new work
- **WHEN** an authorized profile save makes that same saved worker eligible again
- **THEN** the gateway wakes the scheduler to recheck the ready task under the existing limits
- **AND** a previously interrupted attempt still requires an explicit inspection decision
