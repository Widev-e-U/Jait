## ADDED Requirements

### Requirement: Private repository todo and proposal reads
The Rust gateway SHALL treat GET and HEAD on both list aliases as reads and return Cache-Control no-store.

#### Scenario: Owner checks a list
- **WHEN** an owner sends HEAD with or without a JSON message
- **THEN** return 200 without a response body and leave the records on both aliases unchanged

#### Scenario: List access is denied
- **WHEN** an anonymous or foreign account uses GET or HEAD
- **THEN** return 401 or 404 respectively with no-store

#### Scenario: Existing write behavior
- **WHEN** the owner posts a message
- **THEN** preserve creation and expose the saved record on both GET aliases with no-store
