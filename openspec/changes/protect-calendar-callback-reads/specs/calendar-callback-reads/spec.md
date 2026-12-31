## ADDED Requirements

### Requirement: Prevent storage of calendar callback responses
The calendar OAuth callback SHALL send Cache-Control `private, no-store` on GET and HEAD. HEAD SHALL preserve the corresponding status and return an empty body.

#### Scenario: Authorization fails or is incomplete
- **WHEN** a caller supplies a provider error, omits the code or presents an unknown state with a code
- **THEN** the gateway returns a 200 HTML failure response with escaped error text and no token exchange

#### Scenario: Disallowed origin
- **WHEN** a request presents a disallowed origin
- **THEN** the gateway rejects it with 403 before processing any authorization state
