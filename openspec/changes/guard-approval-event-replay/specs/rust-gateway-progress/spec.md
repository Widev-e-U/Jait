## ADDED Requirements

### Requirement: Guard replay of provider approvals

The Rust gateway SHALL stop durable replay before a provider approval with a missing, non-string or blank request ID and report incomplete replay.

#### Scenario: An invalid approval follows a valid one

- **WHEN** an authorized client resumes before a valid approval followed by an invalid approval and a later frame
- **THEN** the client receives the translated approval with its cursor and replay marker followed by replay_required without the raw approval or later frame

#### Scenario: The caller does not own the session

- **WHEN** another account requests that replay
- **THEN** the gateway denies access before returning stored frames
