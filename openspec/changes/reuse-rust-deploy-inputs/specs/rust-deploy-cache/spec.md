## ADDED Requirements

### Requirement: Reuse unchanged deployment inputs
Local Rust deployment SHALL share content-checked timestamp history across linked checkouts and serialize updates with builds.

#### Scenario: Another checkout builds unchanged inputs
- **WHEN** a second checkout builds the same source with the same configuration
- **THEN** Cargo can reuse local packages and stage a separate executable

#### Scenario: A file changes
- **WHEN** a backdated source edit changes the executable
- **THEN** Cargo rebuilds the executable and reuses an unaffected dependency

#### Scenario: Simultaneous deployments
- **WHEN** a second deployment attempts to change history during a build
- **THEN** it stops before changing the shared history
