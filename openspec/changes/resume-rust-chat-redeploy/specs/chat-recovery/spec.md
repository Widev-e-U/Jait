## ADDED Requirements
### Requirement: Rust continues interrupted chats
The gateway SHALL resume eligible interrupted chats with their recorded selection and an internal continuation.
#### Scenario: Restart during a command follow-up
- **WHEN** a background command follow-up is interrupted and its chat remains eligible
- **THEN** the gateway resumes it without adding a user-authored message or rerunning the command
#### Scenario: Productive chat spans deployments
- **WHEN** a recovered turn records a successful tool result at least five minutes into that turn
- **THEN** another restart grants a fresh attempt budget
#### Scenario: Repeated failure
- **WHEN** three attempts fail without qualifying progress
- **THEN** automatic recovery stops even after downtime
