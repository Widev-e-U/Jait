## ADDED Requirements

### Requirement: Managed preview runs offline

The runner SHALL preserve the managed preview protocol fixture and isolate its dependencies.

#### Scenario: The exact managed preview test runs

- **WHEN** the runner exercises the mapped live view test
- **THEN** it SHALL use the checked helper and read-only runtime copies with private socket storage, external networking disabled and no host Docker socket

#### Scenario: Another case runs

- **WHEN** a different test in the same suite runs
- **THEN** it SHALL receive no managed preview helper, Python mounts or preview artifact override

#### Scenario: A dependency changes

- **WHEN** the checked runtime or helper changes during verification
- **THEN** the runner SHALL reject the evidence
