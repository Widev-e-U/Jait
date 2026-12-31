## ADDED Requirements

### Requirement: Private email authorization links
The gateway SHALL send Cache-Control `private, no-store` on GET and HEAD requests to /api/email/connect/:provider.

#### Scenario: Configured owner
- **WHEN** the owner requests a Gmail authorization URL twice
- **THEN** each GET returns a Google authorization URL with fresh state and no client secret and HEAD returns 200 with an empty body

#### Scenario: Connection refused
- **WHEN** another account without credentials, an anonymous caller or the owner with an unknown provider requests a link
- **THEN** the respective statuses are 400, 401 and 400 with no authorization URL, the same cache protection and empty HEAD bodies
