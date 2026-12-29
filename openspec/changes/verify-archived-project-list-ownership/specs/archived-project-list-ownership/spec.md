## ADDED Requirements

### Requirement: Compare archived visibility on the public project list

The archived status of the public project list SHALL be compared through authenticated HTTP in both gateways.

#### Scenario: An owner archives a project with an existing member

- **WHEN** the owner and member request the public archived list
- **THEN** Rust returns the project to the owner and omits it from the member's list
- **AND** the TypeScript reference returns the project to both accounts and omits it for an account without access
