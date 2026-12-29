## ADDED Requirements

### Requirement: Confirm the persisted result of a native chat memory save

The Rust gateway SHALL report a successful native chat memory save only after one authorized write, verification of the full returned record in the same transaction and successful commit. On a skipped, mismatched or failed write it SHALL roll back and return a failure without disclosing record contents or storage details.

#### Scenario: An insert is skipped

- **WHEN** an authorized save of a new fact completes without an error but inserts no row
- **THEN** return no success message or saved record and leave existing memories unchanged
- **AND** allow a subsequent authorized retry to create one record attributed to the actual chat

#### Scenario: A correction does not persist

- **WHEN** the database skips a replacement, rewrites its fields or fails after changing the row
- **THEN** preserve the original record and unrelated memories and report a private failure
- **AND** allow a subsequent authorized correction to keep the previous identifier and creation time

#### Scenario: A saved record is confirmed

- **WHEN** an authorized chat saves or corrects a memory and supplies a different source identifier
- **THEN** use the executing chat and verify scope, content, provenance, creation time, update time and expiry before commit
- **AND** return the usual saved record only after commit, without using shared read access to replace another user's memory

#### Scenario: The binding has changed

- **WHEN** the executing chat changes project or loses authorization before the save reaches the database worker
- **THEN** deny the operation without reading replacement candidates or modifying any memory
