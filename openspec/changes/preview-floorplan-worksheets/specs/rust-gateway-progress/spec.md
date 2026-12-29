## ADDED Requirements

### Requirement: Preview Floorplan worksheets without modifying project files

The Rust gateway SHALL offer a bounded read-only preview of description worksheets for an authorized built Floorplan graph.

#### Scenario: An attached route needs a description

- **WHEN** a file is already described and one of its routes is marked for review
- **THEN** the preview includes the file in its node's worksheet counts

#### Scenario: A user previews worksheets with existing descriptions

- **WHEN** an authorized user requests a worksheet preview
- **THEN** the gateway reports the groups from the built graph
- **AND** the existing worksheet and description files retain their contents

#### Scenario: There is no built map

- **WHEN** the scoped graph is unavailable
- **THEN** the query reports that the project needs a built map
