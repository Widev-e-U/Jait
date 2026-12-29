## ADDED Requirements

### Requirement: Read one npm inventory without side effects
The Linux gateway binary SHALL support an explicit local npm inventory command
that reads one package directory and outputs direct dependency rows without
writing files or accessing the network.

#### Scenario: An npm lock supplies resolved dependency versions
- **WHEN** a caller supplies a package directory with a manifest and an npm lock
- **THEN** the command reports version requests and resolved direct versions
- **AND** if both lock filenames exist it uses the shrinkwrap file

#### Scenario: A preferred input is unsafe
- **WHEN** a manifest or selected lock is linked, invalid, or oversized
- **THEN** the command fails without reporting or falling back to another lock

#### Scenario: Both locks are absent
- **WHEN** a valid manifest has neither lock file
- **THEN** the command reports direct dependencies with unresolved versions
