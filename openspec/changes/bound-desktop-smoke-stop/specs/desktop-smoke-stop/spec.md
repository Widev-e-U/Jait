## ADDED Requirements

### Requirement: Bounded smoke shutdown

The native desktop smoke helper SHALL bound the wait after sending the fallback termination signal and retain the child handle on timeout.

#### Scenario: Child ignores termination

- **WHEN** the spawned child ignores the fallback signal after the graceful deadline
- **THEN** the helper returns a timeout and the caller can reap the same child

#### Scenario: Child exits after termination

- **WHEN** the child exits after receiving the fallback termination signal
- **THEN** the helper reports success only for a zero exit status
