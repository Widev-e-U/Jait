## ADDED Requirements

### Requirement: Protect individual consent reads
The gateway SHALL send Cache-Control private, no-store for successful GET /api/consent/:id reads and preserve access restrictions.

#### Scenario: Owner reads a pending request
- **WHEN** the owner requests the pending decision
- **THEN** the response includes its ID and session and forbids caching

#### Scenario: Request is inaccessible
- **WHEN** credentials are missing, another account reads the request, or the owner reads it after resolution
- **THEN** the gateway returns 401 without credentials or 404 for inaccessible requests without disclosing the request
