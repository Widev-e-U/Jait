## ADDED Requirements

### Requirement: Respect web library build dependencies
Local Rust deployment SHALL compile at most two independent web libraries concurrently and finish all library builds successfully before bundling.

#### Scenario: Two jobs available
- **WHEN** a web rebuild has capacity for two jobs
- **THEN** shared and ui-shared can overlap and both finish before api-client and screen-share start

#### Scenario: Limited resources
- **WHEN** only one job is available
- **THEN** the four packages compile serially in the existing order

#### Scenario: Compiler failure
- **WHEN** one library fails to compile
- **THEN** deployment waits for its sibling and stops before starting the next group or bundling
