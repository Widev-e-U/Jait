## ADDED Requirements

### Requirement: Open the managed Floorplan page within its project

The Rust gateway SHALL read the managed Floorplan viewer page from a regular file beneath the selected project directory using the scoped project reader.

#### Scenario: An authenticated request opens a built map

- **WHEN** the authenticated viewer requests a project with a regular built page
- **THEN** the gateway serves the page with the existing managed viewer shim

#### Scenario: The project map is missing or linked

- **WHEN** the built page is missing or the expected page is a filesystem link
- **THEN** the gateway returns the standard missing-map response
