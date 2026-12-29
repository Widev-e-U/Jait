## ADDED Requirements

### Requirement: Prepare and publish consent snapshots for the original authenticated socket

The Rust WebSocket gateway SHALL bind a consent reconnect snapshot and subscription failure cleanup to the authenticated user socket and credential generation that requested it.

#### Scenario: An authorized socket subscribes

- **WHEN** an authorized user socket subscribes to pending consents
- **THEN** the gateway publishes its authorized current approvals in order with live consent updates
- **AND** the existing session and workflow ownership checks apply

#### Scenario: A socket is replaced during an ownership lookup

- **WHEN** the original socket is replaced with a connection that reuses its client ID or its credentials change
- **THEN** the old subscription cannot deliver approval data to the replacement socket or credentials

#### Scenario: A stale subscription expires

- **WHEN** a queued consent subscription expires after the original socket or its credentials have changed
- **THEN** the gateway leaves the replacement connection available

#### Scenario: A current subscription expires

- **WHEN** a consent snapshot cannot be prepared within the existing limit and the original socket is current
- **THEN** the gateway retires that socket so its client can reconnect for a fresh snapshot
