## ADDED Requirements
### Requirement: Preserve scoped temporary search
The gateway SHALL call the existing temporary memory lookup through a crate-only export while keeping the memory module private and preserving all authorization and context inputs.
#### Scenario: Compile the route for offline verification
- **WHEN** the Rust gateway is built with temporary chat enabled
- **THEN** the route can call the scoped search helper without exposing the memory module or changing the lookup arguments

#### Scenario: Check storage after temporary memory access
- **WHEN** the fixture checks the database for temporary data
- **THEN** it decodes SQLite counts as signed 64-bit integers and requires zero matching records and exactly three seeded memories
