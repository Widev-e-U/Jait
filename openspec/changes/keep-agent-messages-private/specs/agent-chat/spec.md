## ADDED Requirements
### Requirement: Private agent messaging
The gateway SHALL keep individual agent messages private regardless of reporting relationships.
#### Scenario: Message to a manager
- **WHEN** an ordinary chat sends a message with only an agent ID
- **THEN** the gateway uses that profile chat without creating a room
#### Scenario: Implicit room
- **WHEN** a hierarchy room request comes from a direct chat or names a solo agent
- **THEN** the gateway rejects it without creating a room
#### Scenario: Explicit team
- **WHEN** a user creates a named team with selected members
- **THEN** the gateway creates the requested room
