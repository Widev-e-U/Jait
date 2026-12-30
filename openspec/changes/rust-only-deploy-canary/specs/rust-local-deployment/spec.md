## ADDED Requirements
### Requirement: Rust-only deployment probe
Local Rust deployment SHALL probe only the Rust gateway during verification.
#### Scenario: Prepare or stage
- **WHEN** a Rust build is prepared or staged
- **THEN** the Rust health probe runs without starting the TypeScript gateway
#### Scenario: Restart
- **WHEN** deployment defers verification to activation
- **THEN** activation runs the Rust probe and retains recovery on failure
