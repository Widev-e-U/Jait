## ADDED Requirements

### Requirement: Serialize Floorplan scan and build subprocesses per project

The native gateway SHALL allow one active Floorplan scan or build invocation per normalized project directory and continue to share the result of an overlapping request for the same script.

#### Scenario: An authenticated scan arrives during a refresh build

- **WHEN** an authenticated scan request targets a project whose refresh build is running
- **THEN** the scan does not start its subprocess until the build invocation releases the project
- **AND** the build can use the scan cache without the queued scan changing it

#### Scenario: A second project scans during a refresh build

- **WHEN** an authenticated scan request targets a different project while the first project's refresh build is running
- **THEN** the second project's scan can run while the build is active
