## ADDED Requirements

### Requirement: Charge native Plan Run model reviews to the owner

The gateway SHALL apply the owner's existing provider quota and concurrency checks to required model reviews before claiming a task. It SHALL reserve each selected provider once per active attempt and recheck the resolved native provider before model requests. Optional reviews MUST NOT make an otherwise eligible task wait.

#### Scenario: An exhausted reviewer is required by a check-only task

- **WHEN** a required review selects a provider with all the owner's accounts exhausted
- **THEN** leave the task ready without starting an attempt or contacting the provider
- **AND** allow an eligible independent local check and reconsider the review after reset

#### Scenario: Serial reviews share a provider

- **WHEN** the worker and several reviews use the same provider and another review selects a different provider
- **THEN** count one active slot for each distinct provider for the owner
- **AND** defer required work at the per-provider cap without charging another owner

#### Scenario: An optional review cannot run

- **WHEN** an optional review has no capacity at admission or loses capacity before a request
- **THEN** send no request to that provider and record the skipped review as unsuccessful
- **AND** preserve the result of the required checks and all authority checks

#### Scenario: Capacity changes during the attempt

- **WHEN** a required native model request would use an unreserved backend or a newly exhausted provider
- **THEN** prevent the request and interrupt the attempt for inspection without automatic replay
- **AND** preserve cancellation, ownership, prerequisite and model selection controls

#### Scenario: The review remains eligible

- **WHEN** the resolved backend is reserved and available and all authority checks pass
- **THEN** keep deterministic gates first, run the approved review within its read scope and preserve existing redaction
