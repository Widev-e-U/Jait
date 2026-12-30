## ADDED Requirements

### Requirement: Prevent caching session pending requests
The Rust gateway SHALL return Cache-Control private, no-store on successful GET /api/consent/pending/:sessionId responses and retain owner isolation.

#### Scenario: Owner checks pending and resolved requests
- **WHEN** the owner reads the session list before and after approving its only pending request
- **THEN** the first list contains the request and the second is empty, with storage forbidden on both responses

#### Scenario: Anonymous or foreign access
- **WHEN** an anonymous caller or another account requests the session list
- **THEN** the response is 401 or 404 respectively and omits the pending request
