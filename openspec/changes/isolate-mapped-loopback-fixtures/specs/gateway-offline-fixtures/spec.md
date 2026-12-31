## ADDED Requirements

### Requirement: Mapped loopback cases stay isolated

The offline runner SHALL select the six mapped loopback tests by exact suite and test name and preserve network and filesystem isolation.

#### Scenario: An inventory fixture runs

- **WHEN** a mapped team room, screenshot, mobile consent, preview, secret input or unread count test runs
- **THEN** it SHALL run alone by exact name without external networking or writable host mounts
- **AND** only the team room suite SHALL receive the private mounts directory among these six suites

#### Scenario: An unrelated case is requested

- **WHEN** a caller supplies a lookalike suite or a different test in a newly admitted suite
- **THEN** selection SHALL fail before compilation
