## ADDED Requirements

### Requirement: Private last active project reads

The gateway SHALL send Cache-Control `private, no-store` on GET and HEAD /api/projects/last-active and return the GET status without a body on HEAD.

#### Scenario: Explicit project without sessions
- **WHEN** an owner selects a project with no sessions
- **THEN** GET returns that project and a null session with cache storage disabled

#### Scenario: Another account has no selection or activity
- **WHEN** that account reads the route
- **THEN** GET returns null project and session fields without cache storage

#### Scenario: Anonymous request
- **WHEN** an anonymous client sends GET or HEAD
- **THEN** return 401 without cache storage or selection data and with an empty body on HEAD
