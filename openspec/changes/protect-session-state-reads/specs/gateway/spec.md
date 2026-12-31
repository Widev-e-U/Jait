## ADDED Requirements

### Requirement: Prevent caching session state reads

The gateway SHALL send Cache-Control with private, no-store on GET and HEAD for enabled session state routes.

#### Scenario: An owner reads saved state

- **WHEN** an owner reads the complete state or selects a single key
- **THEN** GET returns the corresponding values and HEAD has no body
- **AND** both methods carry the cache directive

#### Scenario: Access fails

- **WHEN** the session is missing, belongs to another user or the request lacks authentication
- **THEN** both methods return 404 for missing or inaccessible sessions and 401 for anonymous callers
- **AND** both methods carry the cache directive and HEAD has no body
