## ADDED Requirements

### Requirement: Offline provider checks use disjoint immutable commands

The matrix SHALL prepare only the command files selected by the exact provider update case. The scripts SHALL match the original versions and checks. Writable data SHALL stay separate from read-only command files without external network access.

#### Scenario: An owner updates a local provider

- **WHEN** the local CLI update test starts
- **THEN** its simulated installer SHALL validate arguments and reject inherited gateway credentials
- **AND** the simulated CLI SHALL require the successful installation marker before reporting the new version

#### Scenario: The periodic provider check runs

- **WHEN** the periodic case starts
- **THEN** only the original version probe SHALL be provided
- **AND** the fixture SHALL reject inherited gateway credentials

#### Scenario: The fixture source or test differs

- **WHEN** the fixture content changes
- **THEN** the runner SHALL reject the change before launch
- **AND** unrelated tests SHALL receive neither command set
