## ADDED Requirements

### Requirement: Diagnose queued writes privately

The Rust gateway SHALL report only a fixed local category when a queued request append fails and SHALL preserve the public persistence error.

#### Scenario: A queued turn cannot start
- **WHEN** the transaction rejects the first queued event
- **THEN** the local diagnostic contains no raw error or user data
- **AND** the write still fails and all transaction guards remain in effect

#### Scenario: Unrecognized error
- **WHEN** no known category matches the failure
- **THEN** the local category is unknown

#### Scenario: Worker wraps a write failure
- **WHEN** the worker wraps a known guard error or SQLite constraint violation
- **THEN** the diagnostic SHALL use the same fixed category as a direct error
- **AND** an unrecognized wrapped error SHALL remain unknown without logging its contents
