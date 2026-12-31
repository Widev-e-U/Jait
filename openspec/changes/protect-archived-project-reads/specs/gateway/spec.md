## ADDED Requirements

### Requirement: Private archived project lists

The gateway SHALL send Cache-Control `private, no-store` on GET and HEAD /api/projects/archived. HEAD SHALL match the GET status and have an empty body.

#### Scenario: An owner has archived a project
- **WHEN** the owner reads the list
- **THEN** GET includes the archived project without allowing cache storage

#### Scenario: An unrelated user has no archived projects
- **WHEN** the user reads the list
- **THEN** GET returns an empty projects array without allowing cache storage

#### Scenario: Anonymous request
- **WHEN** an anonymous client sends GET or HEAD
- **THEN** return 401 without cache storage or project data
