## ADDED Requirements

### Requirement: Skill installation has an unambiguous selection

The Rust gateway SHALL reject repeated decoded top-level installId fields before starting the installer. It SHALL preserve authentication and the ordinary default option when installId is absent.

#### Scenario: An owner sends a repeated option

- **WHEN** a signed-in caller repeats installId literally or using an equivalent JSON escape
- **THEN** the gateway SHALL return HTTP 400 without launching the installer or adding a tool

#### Scenario: A valid option is selected

- **WHEN** a signed-in caller selects one supported option with nested metadata
- **THEN** the installer SHALL receive only the declared package, separated from npm options
- **AND** the response SHALL reflect the updated tool cache

#### Scenario: The caller is anonymous

- **WHEN** an anonymous caller sends an ambiguous installation request
- **THEN** the route SHALL deny authentication before parsing the selection

#### Scenario: The offline installer is isolated

- **WHEN** the exact installation test runs
- **THEN** only that case SHALL receive verified read-only commands
- **AND** private writes SHALL remain non-executable with external network access disabled
