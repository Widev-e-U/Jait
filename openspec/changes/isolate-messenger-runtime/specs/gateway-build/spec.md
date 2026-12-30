## ADDED Requirements
### Requirement: Independent Messenger tests
The workspace SHALL run Messenger history and Matrix unit tests independently of the gateway.
#### Scenario: Focused development
- **WHEN** the Messenger library is tested
- **THEN** its tests run without building the gateway application
### Requirement: Consistent stream checks
Chat writes SHALL verify session ownership and recorded turn state in the writing transaction.
#### Scenario: Missing turn
- **WHEN** an active session has no recorded turn
- **THEN** only a terminal write may complete that turn
#### Scenario: Wrong owner
- **WHEN** another owner requests a write
- **THEN** both batch and terminal paths reject it
