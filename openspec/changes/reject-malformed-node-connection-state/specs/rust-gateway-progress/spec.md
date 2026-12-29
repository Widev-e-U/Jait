## ADDED Requirements

### Requirement: Reject malformed saved node connection state

The Rust node command SHALL reject a saved connection file that cannot be decoded into connection settings before selecting a destination or using a credential.

#### Scenario: An existing state file is malformed

- **GIVEN** the private connection file contains malformed JSON or an invalid settings shape
- **WHEN** the node command starts
- **THEN** it exits with a local error without printing file contents, changing the file, or starting a connection

#### Scenario: A valid connection file can be reused

- **GIVEN** the saved connection settings are valid
- **WHEN** the node command reconnects
- **THEN** the command uses the existing gateway and credential selection rules
