## ADDED Requirements

### Requirement: Sharing updates use the current desktop registration

The gateway SHALL list a resource worker only when the current paired socket has registered for file access and the owner has approved the list request.

#### Scenario: An existing socket changes sharing

- **GIVEN** a paired and registered desktop
- **WHEN** the same socket updates the sharing flag
- **THEN** the approved list SHALL reflect the updated flag without granting terminal access

#### Scenario: A replacement socket reports sharing

- **GIVEN** the previous paired connection remains open
- **WHEN** another socket for the same desktop reports a new sharing flag
- **THEN** the approved list SHALL omit the worker until that socket registers for file access
- **AND** after registration the list SHALL use the new flag without granting terminal access

#### Scenario: The tray notification stays private

- **WHEN** the desktop updates its capabilities
- **THEN** the gateway SHALL keep resource.worker-changed off both sockets
