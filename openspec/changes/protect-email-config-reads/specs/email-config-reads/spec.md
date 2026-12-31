## ADDED Requirements

### Requirement: Private email provider configuration
The gateway SHALL send Cache-Control `private, no-store` on GET and HEAD for /api/email/config without disclosing credentials.

#### Scenario: Only the owner configured Gmail
- **WHEN** the owner and another user read configuration
- **THEN** only the owner sees Gmail enabled, both GET bodies contain only provider flags and both HEAD responses have status 200 and empty bodies

#### Scenario: Anonymous configuration request
- **WHEN** a caller without authentication requests the configuration
- **THEN** GET and HEAD return 401 with the same cache protection and HEAD has no body
