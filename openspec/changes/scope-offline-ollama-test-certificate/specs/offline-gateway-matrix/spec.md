## ADDED Requirements

### Requirement: Only the offline Ollama cloud verification test receives its test certificate

The runner SHALL provide a non-executable, read-only copy of the frozen test certificate only for the exact Linux cloud credential verification test. The network SHALL stay disabled.

#### Scenario: An approved fixture needs its certificate

- **WHEN** the cloud verification test runs
- **THEN** its test certificate SHALL match the frozen digest and be readable at the expected location
- **AND** no server identity file or global trust override SHALL be provided by the runner

#### Scenario: The test or certificate changes

- **WHEN** another test is selected
- **THEN** no test certificate SHALL be mounted
- **AND** a certificate with a changed digest SHALL prevent the approved case from launching
