## ADDED Requirements

### Requirement: Prevent caching of session tool reads

The gateway SHALL send Cache-Control with private, no-store for GET and HEAD on /api/tools/sessions.list and /api/tools/sessions.status while retaining the existing access rules.

#### Scenario: An owner reads active sessions and session status

- **WHEN** an owner requests either endpoint with valid inputs
- **THEN** GET returns the existing owner-scoped data and HEAD returns an empty body
- **AND** both responses carry private, no-store

#### Scenario: Access or validation fails

- **WHEN** a caller lacks authentication, requests another owner's status or omits the session ID for status
- **THEN** the gateway preserves the respective 401, 404 or 400 and sends private, no-store for GET and HEAD
- **AND** HEAD sends no body and other users' lists omit the owner's session
