## ADDED Requirements

### Requirement: Preserve saved Floorplan blueprints during refresh

The authenticated Rust Floorplan refresh route SHALL rebuild an existing blueprint from the fixed project plan. It SHALL preserve the existing scan cache, graph and page when the plan cannot be read or validated. A source map SHALL continue through the existing scan and build path.

#### Scenario: An existing blueprint has an edited plan

- **WHEN** a refresh selects an existing blueprint and its project plan is valid
- **THEN** the refreshed graph and page reflect the edited plan
- **AND** a concurrent scan for the same project waits until the build has consumed the blueprint cache

#### Scenario: The saved plan cannot be used

- **WHEN** the saved plan is missing, invalid or outside the selected project
- **THEN** the refresh reports failure in the existing response shape
- **AND** the existing scan cache, graph and page are preserved

#### Scenario: The current map represents source code

- **WHEN** the current map is an ordinary source map
- **THEN** refresh scans and builds the source map using the existing request and response behavior
