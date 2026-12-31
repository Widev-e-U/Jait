## ADDED Requirements

### Requirement: Retain the approval comparison
The matrix SHALL retain the historical approval candidate exactly once without attributing public delivery to an internal callback.

#### Scenario: Internal emitter
- **WHEN** only the provider emits the approval callback
- **THEN** the matrix retains its comparison without green credit and the public and private counts stay unchanged

#### Scenario: Same-name socket sender
- **WHEN** an outbound socket candidate also exists for the approval event
- **THEN** the socket candidate remains visible once with its own evidence
