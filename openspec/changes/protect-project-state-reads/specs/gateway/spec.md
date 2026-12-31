## ADDED Requirements

### Requirement: Limit project state reads to requested keys and prevent caching

The gateway SHALL honor the project state keys parameter and send Cache-Control with private, no-store on GET and HEAD for project state.

#### Scenario: An owner selects project keys

- **WHEN** an owner sends a single keys value with comma-separated names and surrounding whitespace
- **THEN** return only the selected entries and omit unknown names
- **AND** avoid triggering legacy layout migration when project.ui is outside the selection

#### Scenario: The caller requests the full state

- **WHEN** keys is absent, empty or repeated
- **THEN** retain the reference full-state behavior

#### Scenario: An owner or unauthorized caller requests project state

- **WHEN** the owner, a different user without access or an anonymous caller requests the state
- **THEN** preserve 200, 404 and 401 respectively and include the cache directive
- **AND** HEAD returns the same status and directive with no body
