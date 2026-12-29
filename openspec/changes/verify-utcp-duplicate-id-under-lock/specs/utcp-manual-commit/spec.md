## ADDED Requirements

### Requirement: UTCP add proposals require a unique saved manual ID under the commit lock

An approved UTCP add proposal SHALL be ineligible if the current saved configuration contains multiple rows for its target ID.

#### Scenario: Another owner claims the same ID while a proposal waits

- **WHEN** a caller with one-time consent waits for the configuration lock and another owner's row is saved alongside the original row for the target ID
- **THEN** locked validation refuses the candidate in either row order
- **AND** the stored document remains byte-for-byte unchanged
