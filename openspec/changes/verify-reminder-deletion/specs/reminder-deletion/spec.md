## ADDED Requirements

### Requirement: Verify removal before acknowledging a reminder deletion

The native Rust reminder endpoint SHALL report success only after deleting one authorized row and committing the operation. It SHALL preserve the distinction between an absent reminder and a failed deletion of a matched reminder.

#### Scenario: An ordinary reminder deletion changes nothing

- **WHEN** an owned reminder has the same ID as an engine memory and storage skips the matched reminder delete
- **THEN** return the generic database failure and leave both records intact
- **AND** do not invoke the memory port

#### Scenario: A failure follows a mutation

- **WHEN** storage reports failure after applying a reminder or engine memory deletion
- **THEN** roll back the mutation and return the existing failure response without private database details
- **AND** preserve unrelated records and the original target for a retry

#### Scenario: The caller retries after recovery

- **WHEN** the owner retries a previously failed deletion with a colliding reminder and memory ID
- **THEN** remove only the reminder and report success
- **AND** a later request can remove the owned memory and a subsequent request returns the normal missing result

#### Scenario: No authorized target exists

- **WHEN** a caller supplies a missing ID or one that matches only another user's records
- **THEN** return the normal missing result without changing any record
