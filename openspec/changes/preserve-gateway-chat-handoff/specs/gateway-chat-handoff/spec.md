## ADDED Requirements
### Requirement: Preserve Rust selection
TypeScript activation SHALL retain the previous Rust release paths.

#### Scenario: Update the TypeScript launcher
- **WHEN** a generated Rust override is replaced
- **THEN** the new launcher retains the pinned executable and releases directory without copying unrelated settings

### Requirement: Transfer interrupted requests
Offline import SHALL transfer eligible active owner requests once with bounded attempts.

#### Scenario: Switch during an ordinary request
- **WHEN** the current TypeScript marker matches an unfinished owner request and registered transcript
- **THEN** Rust recovers the recorded provider and model once and TypeScript cannot replay the marker

#### Scenario: Ignore unsafe requests
- **WHEN** a marker is stale, completed, unowned or unsupported
- **THEN** no native recovery is scheduled for it

#### Scenario: Return after newer Rust work
- **WHEN** an older TypeScript marker survives a later owner-authored Rust request
- **THEN** TypeScript retires the superseded marker without replaying it
