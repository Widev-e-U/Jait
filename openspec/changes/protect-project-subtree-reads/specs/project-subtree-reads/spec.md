## ADDED Requirements

### Requirement: Private project hierarchy

The gateway SHALL send Cache-Control `private, no-store` on GET and HEAD /api/projects/:id/subtree. HEAD SHALL match GET status with an empty body.

#### Scenario: Owner reads the hierarchy
- **WHEN** the owner requests the subtree
- **THEN** return 200 and preserve descendant identifiers and counts on GET

#### Scenario: Another account requests the hierarchy
- **WHEN** an unrelated user requests the subtree
- **THEN** return 404 without hierarchy data

#### Scenario: Missing authentication
- **WHEN** an anonymous client requests the subtree
- **THEN** return 401 without hierarchy data
