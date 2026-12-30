## ADDED Requirements

### Requirement: Pending consent list privacy
The gateway SHALL send Cache-Control with private, no-store on successful GET /api/consent/pending responses.

#### Scenario: An owner has a pending request
- **WHEN** the owner and another account list pending requests
- **THEN** only the owner sees the request and both lists prohibit storage

#### Scenario: Request resolved
- **WHEN** the owner lists requests after approving the only pending request
- **THEN** the empty list still prohibits storage
