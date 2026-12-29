## ADDED Requirements

### Requirement: Recheck the current saved worker before Plan Run dispatch and retry

The Rust gateway SHALL check the current owner-scoped worker profile against the worker stored for a Plan Run task before it claims an attempt or accepts a retry of an interrupted attempt. It SHALL preserve the existing run controls and dependency rules.

#### Scenario: An owner pauses a saved worker before dispatch

- **GIVEN** a queued task uses that saved worker and another task requires its result
- **WHEN** the dispatcher considers the task and the worker is paused, missing, outside the owner's scope or no longer matches the frozen worker selection
- **THEN** the gateway does not claim an attempt, allocate a workspace or unlock the dependent task
- **AND** an eligible independent task can still be dispatched under the existing limits

#### Scenario: The saved worker becomes available again

- **WHEN** the same owner restores the original profile for a queued task that has no interrupted attempt
- **THEN** the gateway can dispatch it when its existing prerequisites and resource checks are satisfied

#### Scenario: The owner requests a retry while the worker is unavailable

- **WHEN** the owner asks to retry an interrupted task whose saved worker is unavailable or has changed
- **THEN** the gateway reports a conflict and leaves the attempt and run unchanged
- **AND** the owner can still record a failure or submit a new retry decision when the original worker is available
