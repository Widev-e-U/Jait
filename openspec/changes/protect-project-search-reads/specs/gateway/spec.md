## ADDED Requirements

### Requirement: Keep project search results private

The gateway SHALL send Cache-Control private, no-store for GET and HEAD on /api/projects/search and apply identical access checks to both.

#### Scenario: An authenticated member searches

- **WHEN** a member supplies one trimmed nonempty q value
- **THEN** GET includes matching visible sessions and excludes hidden sessions
- **AND** HEAD returns the same status with an empty body and both responses forbid storage

#### Scenario: The search is ambiguous or blank

- **WHEN** q is missing, blank or repeated after URL decoding
- **THEN** authenticated GET returns empty projects and personalSessions arrays without cache storage

#### Scenario: Authentication is missing

- **WHEN** an anonymous caller searches using GET or HEAD
- **THEN** the gateway returns 401 without cache storage or session data and HEAD has no body
