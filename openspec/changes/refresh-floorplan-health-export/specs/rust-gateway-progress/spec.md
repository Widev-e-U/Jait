## ADDED Requirements

### Requirement: Refresh Floorplan Health in shared exports

The Rust gateway SHALL refresh an included Floorplan Health object from the selected project's saved dismissal list. It SHALL read the list through the scoped regular-file reader, omit private reasons, and recalculate the visible count for each severity. The shared copy SHALL preserve the existing offline policy and leave the project's files unchanged.

#### Scenario: The saved list changes after the map build

- **WHEN** a Health export includes issues whose saved dismissals cover a line move and a legacy record with no saved severity, but another issue has a new occurrence in the same file, one changed severity, and one had its dismissal removed
- **THEN** the export keeps the moved-line and legacy issues dismissed, restores the other issues, and reports one high, one medium, and one low issue for the comparison fixture
- **AND** the exported dismissal list omits private reasons

#### Scenario: The current dismissal list is cleared

- **WHEN** a Health export uses a map built with old dismissals and the current saved list is empty
- **THEN** the export omits the old dismissal list and reports one high, one medium, and three low issues for the comparison fixture

#### Scenario: The current dismissal path is unsafe or unavailable

- **WHEN** the current list is missing, malformed, or cannot be opened as a scoped regular file
- **THEN** the gateway treats the saved list as empty and exposes no dismissal records from that path

#### Scenario: The export excludes Health

- **WHEN** the requested export omits Health
- **THEN** the shared page omits Health and does not read the dismissal list
