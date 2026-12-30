## ADDED Requirements

### Requirement: Require complete approval fields in stored replay

The Rust gateway SHALL stop session event and trajectory replay before a provider approval whose tool is missing, non-string or blank or whose args key is absent.

#### Scenario: An incomplete approval follows a valid approval

- **WHEN** an owner resumes either stream before a valid approval with explicit null arguments followed by an incomplete approval and a token
- **THEN** the gateway delivers only the valid approval at its cursor and a replay_required notice without the incomplete approval or token

#### Scenario: Another owner attempts replay

- **WHEN** another account requests either stream
- **THEN** access is denied without any stored frame
