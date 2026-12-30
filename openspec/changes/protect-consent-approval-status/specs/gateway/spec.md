## ADDED Requirements

### Requirement: Protect session approval status reads
The gateway SHALL send Cache-Control private, no-store on successful GET /api/consent/pending/:sessionId/approve-all responses and preserve session ownership.

#### Scenario: Owner checks session approval
- **WHEN** the owner reads the status before enabling approval, after enabling it and after clearing it
- **THEN** each response forbids storage and returns the session ID and current approval flag

#### Scenario: Access is denied
- **WHEN** the request lacks credentials or belongs to a different account
- **THEN** the gateway returns 401 or 404 respectively without exposing the approval flag
