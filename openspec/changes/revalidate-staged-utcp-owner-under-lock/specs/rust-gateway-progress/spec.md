## ADDED Requirements

### Requirement: Revalidate a staged UTCP manual while holding its commit lock

An unmounted Rust UTCP commit candidate SHALL retain the authenticated one-time decision, exact proposed manual and prior target. The gateway SHALL serialize admission for the scoped state document and return a guarded candidate only when the caller can still act, the stored target matches consent and cancellation has not been observed.

#### Scenario: An approved target changes before the lock is acquired

- **WHEN** a caller has approved a staged manual and the target changes owner, changes content or is created while the caller waits for serialization
- **THEN** the gateway rejects the candidate under the lock and preserves the current document

#### Scenario: The caller cancels during lock admission

- **WHEN** cancellation is observed while waiting for the lock or before the guarded candidate is handed back
- **THEN** the gateway rejects the candidate and preserves the current document

#### Scenario: Consent and the target are still current

- **WHEN** the original owner stays eligible, the one-time decision matches the proposal and the stored target matches the approved snapshot
- **THEN** the gateway returns the guarded candidate and preserves unrelated rows
