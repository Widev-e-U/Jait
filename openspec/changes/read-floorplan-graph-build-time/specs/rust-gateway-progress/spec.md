## ADDED Requirements

### Requirement: Report the recorded Floorplan graph build time

The native Floorplan status response SHALL prefer the graph's top-level string build timestamp, then its nested string build timestamp, then the HTML modification time. The gateway SHALL retain the existing authentication, scoped file reads, and map availability checks.

#### Scenario: HTML is copied after a map is built

- **WHEN** an authenticated Floorplan status request reads a current graph and a later copy of the map HTML
- **THEN** it reports the graph metadata build time and marks the map available

#### Scenario: A legacy graph has a top-level timestamp

- **WHEN** the graph supplies a top-level string timestamp
- **THEN** the gateway reports that timestamp

#### Scenario: The graph has no string timestamp

- **WHEN** neither graph timestamp is a string
- **THEN** the gateway reports the HTML modification time if available or null otherwise
