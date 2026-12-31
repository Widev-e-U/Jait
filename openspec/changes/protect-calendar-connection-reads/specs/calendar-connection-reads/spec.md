## ADDED Requirements

### Requirement: Private calendar authorization responses
GET and HEAD /api/calendar/connect/google SHALL send Cache-Control `private, no-store` on success and refusal. HEAD SHALL return the corresponding GET status with an empty body.

#### Scenario: Configured account
- **WHEN** an authenticated account starts Google authorization using its own saved configuration
- **THEN** GET returns 200 with a fresh state, callback URI and S256 challenge without the client secret

#### Scenario: Unconfigured account
- **WHEN** another account has no saved configuration
- **THEN** the gateway returns 400 without an authorization URL or the configured account's state

#### Scenario: Anonymous request
- **WHEN** the caller lacks authentication
- **THEN** the gateway returns 401 without authorization details
