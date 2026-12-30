## ADDED Requirements

### Requirement: Recheck the evidence of a scheduled skill review

The Rust gateway SHALL verify that the same completed delivery Thread, source chat, completion and ordered excerpt remain eligible for the owner and project before recording a scheduled skill review. It SHALL make that comparison and any proposal insert in one transaction. A proposed change SHALL enter the existing authenticated owner review flow.

#### Scenario: An authorized source remains current

- **WHEN** an enabled scheduled review returns a valid candidate and its source is still eligible and unchanged
- **THEN** the gateway records a pending proposal subject to the existing base and content checks
- **AND** the active skill remains unchanged pending approval
- **AND** a different delivery finishing meanwhile does not invalidate the reviewed source

#### Scenario: The source is edited or loses project eligibility

- **WHEN** the bounded excerpt changes or its completed Thread or source chat no longer belongs to the authorized project when the model responds
- **THEN** the gateway rejects the stale result without storing a proposal or marking the source reviewed
- **AND** the active skill remains unchanged

#### Scenario: The model finds no improvement

- **WHEN** the model reports no change
- **THEN** the gateway records the completed review only if its source is still eligible and unchanged
- **AND** it stores no proposal
