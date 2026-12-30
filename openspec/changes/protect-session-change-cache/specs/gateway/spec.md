## ADDED Requirements
### Requirement: Private recorded session changes
The Rust gateway SHALL prevent storage of successful session change reads and preserve access controls.
#### Scenario: An owner reads a valid change
- **WHEN** the owner requests a recorded session change
- **THEN** the gateway returns status 200 with the existing change object and Cache-Control: private, no-store
#### Scenario: The caller lacks access or the record is invalid
- **WHEN** a caller lacks authentication, owns another session or requests an invalid record
- **THEN** missing authentication returns 401 and foreign or invalid records return 404
