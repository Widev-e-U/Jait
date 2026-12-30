## ADDED Requirements

### Requirement: Prevent caching of secret metadata
The gateway SHALL send Cache-Control private, no-store on successful GET /api/secrets reads and preserve ownership and redaction.

#### Scenario: Owner lists saved secrets
- **WHEN** an owner lists secrets before saving, after saving and with a type filter
- **THEN** all successful responses forbid storage and omit secret values

#### Scenario: Another account or anonymous caller
- **WHEN** another account with no secrets or an anonymous caller requests the list
- **THEN** the account receives an empty non-cacheable list and the anonymous request receives 401
