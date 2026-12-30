## ADDED Requirements
### Requirement: Shared stream privacy
The Rust gateway SHALL forbid caching of shared session streams while enforcing current project membership.
#### Scenario: Authorized member connects
- **WHEN** a member opens a shared stream
- **THEN** the filtered snapshot arrives with Cache-Control directives private, no-store, no-cache and no-transform
#### Scenario: Owner revokes membership
- **WHEN** the owner removes the member
- **THEN** the stream terminates and a reconnect is denied
