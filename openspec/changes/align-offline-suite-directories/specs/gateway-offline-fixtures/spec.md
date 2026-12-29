## ADDED Requirements

### Requirement: Offline suites use the correct private directory

The matrix runner SHALL replace the derived directory for a suite with a known exception only when the suite identifier matches exactly. Temporary mounts SHALL remain non-executable, private and size limited.

#### Scenario: An affected suite creates fixture state

- **WHEN** an affected binary runs offline
- **THEN** the container SHALL supply the private directory declared by the Rust fixture instead of its unused derived name
- **AND** the root SHALL remain read-only and the network disabled

#### Scenario: A similar suite name is selected

- **WHEN** a suite has a longer name beginning with an affected suite identifier
- **THEN** it SHALL receive only its own standard directories and no exception
