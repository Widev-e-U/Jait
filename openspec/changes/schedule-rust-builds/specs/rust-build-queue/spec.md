## ADDED Requirements
### Requirement: Schedule gateway work fairly
Linux gateway commands SHALL serialize writers while favoring deployment and permitting background progress.

#### Scenario: Mixed queue
- **WHEN** deployments and ordinary jobs wait together
- **THEN** a deployment can pass a waiting ordinary job but consecutive deployment wins cannot starve it

#### Scenario: Web preparation
- **WHEN** another job holds the command lock
- **THEN** deployment can prepare assets before requesting the lock for compilation

### Requirement: Share active work
The runner SHALL share matching concurrent builds and tests and keep changed inputs separate.

#### Scenario: Identical callers
- **WHEN** two matching requests overlap
- **THEN** both receive the same output and exit status from one execution

#### Scenario: Different inputs
- **WHEN** source, options or environment differ
- **THEN** callers execute independently

### Requirement: Release and inspect admission
The runner SHALL release admission after copying supported native gateway test executables and expose live job state.

#### Scenario: Independent execution
- **WHEN** an eligible gateway unit test runs a private copy
- **THEN** the next build may start before that test finishes

#### Scenario: Queue inspection
- **WHEN** the user inspects the queue
- **THEN** running and waiting jobs show their type and timing without exposing command arguments
