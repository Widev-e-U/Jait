## ADDED Requirements

### Requirement: Prevent storage of agent status responses
The Rust gateway SHALL return Cache-Control private, no-store for GET and HEAD on /api/agent-control while preserving owner boundaries and authentication.

#### Scenario: Only one owner halts
- **WHEN** two owners read their state while one is halted
- **THEN** each receives only their own status with storage prohibited and HEAD returns no body

#### Scenario: Resume
- **WHEN** the halted owner resumes and reads state again
- **THEN** the response reports the resumed state with storage prohibited

#### Scenario: Missing authentication
- **WHEN** an anonymous client requests status with GET or HEAD
- **THEN** the gateway rejects both with 401 and storage prohibited and HEAD has no body
