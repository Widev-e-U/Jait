## ADDED Requirements

### Requirement: Validated browser benchmark samples

The offline native comparison SHALL require each sample to contain the
expected sequence of named browser operations before reporting timings.

#### Scenario: Complete samples

- **WHEN** every sample contains the expected sequence with valid durations
- **THEN** the comparison reports total and per-tool statistics matching the reference conventions

#### Scenario: Incompatible samples

- **WHEN** a sample omits, reorders or substitutes an operation or gives an invalid duration
- **THEN** the comparison rejects the batch before returning statistics
