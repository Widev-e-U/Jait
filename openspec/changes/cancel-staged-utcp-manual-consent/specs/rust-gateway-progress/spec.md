## ADDED Requirements

### Requirement: Cancel a staged UTCP manual consent request

The unmounted Rust UTCP manual stage SHALL stop when its authenticated caller cancels. It SHALL settle its own pending consent through the existing queue and return a candidate only after an eligible one-time decision and a current staging authorization check.

#### Scenario: The caller cancels before a consent request

- **WHEN** an otherwise eligible caller is canceled before starting the manual stage
- **THEN** the stage returns no candidate and leaves the pending consent queue empty

#### Scenario: The caller cancels while consent is pending

- **WHEN** the caller cancels while the request is waiting for its owner
- **THEN** the request settles as canceled and a later approval cannot authorize it
- **AND** other pending requests retain their existing decisions and ownership

#### Scenario: The caller cancels after a one-time decision

- **WHEN** a matching one-time approval has settled and the caller cancels before the stage returns the proposal
- **THEN** the stage returns no candidate, preserves the settled decision, and leaves the manual configuration unchanged

#### Scenario: The caller stays active through the decision

- **WHEN** the original owner approves the exact proposal once and the chat and saved target are current
- **THEN** the stage returns the in-memory proposal and leaves the manual configuration unchanged
