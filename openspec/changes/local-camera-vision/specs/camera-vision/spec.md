## ADDED Requirements
### Requirement: Local setup
Jait SHALL enumerate without capture and verify approved downloads.
#### Scenario: Offline
- **WHEN** release discovery fails
- **THEN** report verified cached options and uncertainty about updates
### Requirement: Bounded analysis
Jait SHALL require individual approval and discard frames after analysis.
#### Scenario: Denial
- **WHEN** approval is denied
- **THEN** no camera opens
#### Scenario: Disconnect
- **WHEN** a selected camera disappears
- **THEN** stop and release it without switching devices

### Requirement: Embedded camera inputs
The Rust binary test runner SHALL track the embedded camera worker and its tool definitions.
#### Scenario: An embedded camera file changes
- **WHEN** the worker or the definitions change after the runner records its inputs
- **THEN** the runner rejects the mismatched inputs
