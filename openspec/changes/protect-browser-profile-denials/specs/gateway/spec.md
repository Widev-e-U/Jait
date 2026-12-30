## ADDED Requirements
### Requirement: Browser profile read denials
The gateway SHALL prevent storage of authentication denials from GET /api/browser-profiles without changing the authentication decision.

#### Scenario: Signed-out reader
- **WHEN** a request has no credentials
- **THEN** the gateway returns 401 with login_required and Cache-Control set to no-store

#### Scenario: Authenticated reader
- **WHEN** a new account requests its profiles
- **THEN** the gateway returns 200 with no-store and the empty profile state
