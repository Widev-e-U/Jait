## ADDED Requirements

### Requirement: Recheck Plan Run prerequisites through retry and settlement

The Rust gateway SHALL require passed prerequisites from the same run before accepting a retry of an interrupted native task. It SHALL verify that the direct prerequisites remain passed and their available summary inputs remain unchanged at existing execution checks and at settlement.

#### Scenario: An interrupted task has lost a prerequisite

- **WHEN** an owner inspects an interrupted task and requests a retry while a required task is missing or no longer passed
- **THEN** return a conflict without applying any decisions in that request, consuming attempts or clearing the pause
- **AND** keep the existing foreign-owner denial

#### Scenario: The gateway receives a retry after the prerequisite stops passing

- **WHEN** the owner submits a valid retry to the authenticated resume endpoint for a paused native run whose prerequisite is unpassed
- **THEN** return HTTP 409 and leave the run and its attempt history intact
- **AND** deny the same request without authentication or from another account
- **AND** allow a fresh attempt through the same endpoint after the prerequisite is restored

#### Scenario: The owner declines a retry or the prerequisite is restored

- **WHEN** the owner records a valid fail decision or retries after all prerequisites pass
- **THEN** preserve the fail path or make the retry eligible for the existing scheduler checks
- **AND** capture current dependency summaries when claiming the new attempt

#### Scenario: A prerequisite changes after claim

- **WHEN** a prerequisite disappears, stops passing or supplies a different summary during a dependent attempt
- **THEN** deny further work at the next admission check and reject the stale result at settlement
- **AND** leave the affected current attempt interrupted for inspection without saving the submitted report or revealing dependency contents
- **AND** keep downstream work waiting and unrelated eligible tasks available

#### Scenario: Dependencies remain current

- **WHEN** prerequisites and their available summaries still match the claimed inputs and other checks pass
- **THEN** accept normal execution and settlement, including passed prerequisites without a summary
- **AND** preserve owner halt, cancellation, worker eligibility and attempt identity checks
