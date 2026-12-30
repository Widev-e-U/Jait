## ADDED Requirements

### Requirement: Preserve evidence across inventory refreshes
The inventory SHALL describe live declarations and retain archived contracts without transferring verified claims to changed files.

#### Scenario: Persona declarations move
- **WHEN** a migration test shifts the existing persona cases
- **THEN** each current declaration appears at its live location with pending status and no inherited report

#### Scenario: Unchanged evidence
- **WHEN** the inventory is recaptured
- **THEN** byte-identical tests keep their reviewed mappings and retained contracts remain intact

### Requirement: Distinguish provider callbacks from socket frames
The inventory SHALL record the ACP approval callback separately without awarding WebSocket test credit.

#### Scenario: Internal approval
- **WHEN** the ACP provider calls its internal event emitter with tool.approval-required
- **THEN** the callback remains inventoried outside the socket rows

#### Scenario: Direct send
- **WHEN** a gateway sender uses the same literal in a socket frame
- **THEN** the outbound candidate is detected even if the internal callback is also present
