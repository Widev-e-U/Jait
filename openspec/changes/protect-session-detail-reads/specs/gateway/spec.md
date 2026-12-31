## ADDED Requirements

### Requirement: Keep session details and agent chat lists out of caches

The gateway SHALL send Cache-Control with private, no-store for GET and HEAD on /api/sessions/:id and /api/sessions/agent-chats while preserving authentication and access rules.

#### Scenario: An owner or another user reads agent previews

- **WHEN** a caller requests the agent chat list
- **THEN** the owner sees the existing preview and a second user sees an empty list in the isolated fixture
- **AND** anonymous access returns 401 and both methods carry the cache directive with empty HEAD bodies

#### Scenario: A caller reads individual session metadata

- **WHEN** a caller requests an unshared session
- **THEN** the owner receives 200, a different user receives 404 and anonymous access returns 401
- **AND** missing sessions return 404 and both methods carry the directive with empty HEAD bodies
