## ADDED Requirements
### Requirement: Private session goal history
The Rust gateway SHALL prevent storage of successful session loop reads and retain owner authorization.
#### Scenario: Owner reads a session loop
- **WHEN** an owner requests an empty or populated loop
- **THEN** the gateway returns status 200 with the existing loop and history fields and Cache-Control: private, no-store
#### Scenario: Another account requests the loop
- **WHEN** another account requests that session's loop
- **THEN** the gateway returns 404
