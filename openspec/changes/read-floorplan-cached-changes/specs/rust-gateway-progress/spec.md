## ADDED Requirements

### Requirement: Read cached Floorplan changes

The managed Floorplan query SHALL provide a bounded read-only view of the latest refresh cache for an authorized built graph.

#### Scenario: An older cache omits a change list

- **WHEN** a refresh cache omits a change list and contains a valid changed file
- **THEN** the query lists that file and treats the omitted list as empty
- **AND** the query includes an exact matching graph card when one exists

#### Scenario: The cache is linked outside the project

- **WHEN** the scoped refresh cache is a symbolic link
- **THEN** the query reports that the cache could not be read
- **AND** the query leaves the graph and cache untouched
