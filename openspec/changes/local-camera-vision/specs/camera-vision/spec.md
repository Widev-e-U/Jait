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
