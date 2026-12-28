## ADDED Requirements
### Requirement: Direct Rust restart
The installer SHALL support explicit full Rust redeployment with a single Rust server slot.
#### Scenario: Live Rust gateway
- **WHEN** a direct restart is requested
- **THEN** the installer builds first and stops the managed service before the Rust canary and publication
#### Scenario: Failed canary
- **WHEN** the candidate fails its isolated check
- **THEN** the installer starts the previous service without publishing the candidate
