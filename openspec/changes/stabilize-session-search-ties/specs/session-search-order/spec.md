## ADDED Requirements

### Requirement: Stable order for tied search candidates

Within each source, native Session Search SHALL order equally relevant records with the same timestamp by ascending record ID before applying the candidate limit.

#### Scenario: Reverse insertion order

- **WHEN** equivalent owner-scoped message or activity fixtures are inserted in opposite orders
- **THEN** a one-result search selects the same record in both fixtures
