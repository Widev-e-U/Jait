## ADDED Requirements

### Requirement: Private email discovery
The gateway SHALL send `Cache-Control: private, no-store` on email discovery GET and HEAD responses while preserving authentication and validation.

#### Scenario: Invalid discovery input
- **WHEN** an authenticated caller omits the address or supplies owner@localhost
- **THEN** GET retains the existing 400 error and HEAD returns 400 without a body, both with the private policy and without a provider lookup

#### Scenario: Anonymous discovery
- **WHEN** the caller lacks authentication
- **THEN** GET and HEAD retain 401 with the private policy and HEAD has no body
