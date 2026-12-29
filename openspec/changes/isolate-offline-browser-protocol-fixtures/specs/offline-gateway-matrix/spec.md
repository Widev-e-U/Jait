## ADDED Requirements

### Requirement: Keep browser protocol simulations isolated
The offline runner SHALL provide only the matching original simulator and a checked read-only Python runtime to each explicitly selected browser protocol test.

#### Scenario: Exercise both simulations
- **WHEN** the profile and managed preview cases run
- **THEN** the original protocol assertions run without a real engine socket, host directories, external networking or executable writable storage
- **AND** the preview socket fits in private container storage

#### Scenario: Reject changed dependencies
- **WHEN** a simulator, interpreter, library or staged copy changes during preparation or verification
- **THEN** the runner rejects the affected evidence

#### Scenario: Keep neighboring cases unchanged
- **WHEN** another test runs in the same suite
- **THEN** it receives neither the simulation runtime nor the preview override
