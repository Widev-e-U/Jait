## ADDED Requirements

### Requirement: Scope offline ACP provider commands
The matrix SHALL restrict provider commands to the exact ACP test and keep marker storage private, writable and non-executable.

#### Scenario: Probe and login use different commands
- **WHEN** the runner selects the status or login case
- **THEN** only that case receives its read-only commands, with networking disabled and the original provider responses preserved

#### Scenario: Reject changed commands
- **WHEN** a mounted command differs from its frozen source or the wrong directory is supplied
- **THEN** verification fails before accepting provider evidence

#### Scenario: Preserve authentication boundaries
- **WHEN** a different user submits a terminal code or the login command receives gateway provider settings
- **THEN** the login fixture records no code for the other user and rejects leaked settings
