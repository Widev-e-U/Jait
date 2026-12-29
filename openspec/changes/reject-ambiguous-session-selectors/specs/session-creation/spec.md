## ADDED Requirements

### Requirement: Session routing selectors are unambiguous

The Rust gateway SHALL reject an authenticated session creation request with repeated top-level projectId, projectPath, or nodeId fields.

#### Scenario: A routing field appears more than once

- **GIVEN** an authenticated client sends JSON with a repeated session routing field
- **WHEN** POST /api/sessions parses the body
- **THEN** the gateway SHALL return HTTP 400 without creating a session or project

#### Scenario: Routing fields appear once

- **GIVEN** an authenticated client sends one value per routing field
- **WHEN** POST /api/sessions parses the body
- **THEN** the gateway SHALL apply the existing routing and ownership checks
