## ADDED Requirements

### Requirement: Authorize and commit a chat edit as one operation

The Rust gateway SHALL require the admitted active owner and unchanged project binding at the point of message selection and SHALL remove only the selected suffix in one verified transaction.

#### Scenario: Authority changes during cancellation

- **WHEN** a session changes owner, ceases to be active, disappears or changes project identifier or path after admission
- **THEN** return the existing missing-session error without resolving the selector or modifying messages

#### Scenario: A suffix deletion is incomplete

- **WHEN** a later deletion fails, is ignored or leaves an unexpected set of message identifiers
- **THEN** report failure and restore the original prefix, suffix and index entries
- **AND** allow a newly authorized retry after the cause is removed

#### Scenario: A current owner edits a prompt

- **WHEN** the current owner selects a valid message by visible identifier, end offset or index
- **THEN** retain assistant fallback and expected-content re-anchoring and remove the selected user row and following rows including tool rows
- **AND** preserve earlier messages and unrelated sessions

#### Scenario: A selector no longer matches

- **WHEN** the requested message is missing or the expected text cannot be found
- **THEN** retain the existing missing or conflict response and leave stored messages intact
