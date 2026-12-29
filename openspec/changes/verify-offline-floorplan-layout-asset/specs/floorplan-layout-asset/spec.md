## ADDED Requirements

### Requirement: Offline layout engine delivery

The authenticated Floorplan viewer SHALL preserve one copy of the bundled inline
layout script and the script hash that permits it to execute.

#### Scenario: Serve a built map

- **WHEN** an authenticated request retrieves a map built with the bundled skill
- **THEN** the generated and served pages contain the same single inline layout script
- **AND** their policy lists the exact script hash and limits connections to the page origin
