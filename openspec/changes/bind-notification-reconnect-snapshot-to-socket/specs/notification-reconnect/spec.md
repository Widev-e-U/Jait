## ADDED Requirements

### Requirement: Publish saved notifications to the originating socket

The Rust WebSocket gateway SHALL bind a notification reconnect snapshot to the authenticated user connection and generation that requested it. It SHALL apply the existing owner and session checks to the saved notification state.

#### Scenario: An authorized device reconnects

- **WHEN** a current authenticated socket subscribes to chat notifications
- **THEN** it receives the user's authorized chat notification state and delivery records in the existing shape

#### Scenario: The connection changes during the lookup

- **WHEN** the socket is replaced with a connection that reuses its client ID and generation, or the socket reauthenticates before the lookup returns
- **THEN** the old subscription cannot publish notification state to the changed connection
- **AND** a new authorized subscription may retrieve current state

#### Scenario: Notification state cannot be loaded

- **WHEN** the saved-state lookup is unavailable or expires
- **THEN** the subscription does not publish an empty state in place of the unavailable result
