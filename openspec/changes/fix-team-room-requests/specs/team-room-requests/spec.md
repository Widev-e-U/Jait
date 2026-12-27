## ADDED Requirements
### Requirement: Team room request headers
The web client SHALL advertise JSON only when sending a JSON body and preserve authentication.

#### Scenario: List, open or remove a room
- **WHEN** a signed-in user lists rooms, loads a page or removes a room
- **THEN** the request carries authorization and omits Content-Type

#### Scenario: Create or post
- **WHEN** the user creates a room or sends a message
- **THEN** the request carries authorization and a JSON content type
