## ADDED Requirements

### Requirement: Incremental local Rust deployment
The local deploy controller SHALL enable Cargo incremental compilation for every gateway build.

#### Scenario: Default local deployment
- **WHEN** no profile is selected
- **THEN** Cargo builds in debug mode with incremental compilation enabled

#### Scenario: Conflicting environment
- **WHEN** the caller requests debug or release with CARGO_INCREMENTAL=0
- **THEN** Cargo uses the requested profile with CARGO_INCREMENTAL=1
