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

#### Scenario: An identical document appears in a replacement directory

- **WHEN** the approved manual's state directory is replaced while the caller waits for serialization, even with identical document bytes
- **THEN** the gateway rejects the candidate and preserves both documents


#### Scenario: The authenticated caller loses gateway ownership while queued

- **WHEN** the original owner approves a staged manual once and another user becomes the gateway owner before the commit lock is acquired
- **THEN** the gateway rejects the candidate under the lock and preserves the document, even though the original chat and approved target still match

#### Scenario: An approved chat is archived while queued

- **WHEN** the owner approves once and the chat is archived while waiting for the manual lock
- **THEN** validation rejects the candidate, releases the lock and leaves the document intact even though both owners still match

#### Scenario: An active chat changes owners while queued

- **WHEN** the owner approves once and the active chat moves to another account before lock admission
- **THEN** the gateway rejects the candidate under the lock, releases the lock and preserves the manual bytes even if gateway ownership is unchanged
