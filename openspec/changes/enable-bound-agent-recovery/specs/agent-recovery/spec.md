## ADDED Requirements
### Requirement: Project check coordination
An assigned project check SHALL coordinate within its admitted room from a separate checkout while respecting stops and current permissions.
#### Scenario: Same room
- **WHEN** a current check delegates an authorized next step from its worktree
- **THEN** the worktree path alone does not prevent delivery
#### Scenario: Stale check
- **WHEN** the goal changes or the source is no longer authorized
- **THEN** the previous binding cannot authorize delegation
### Requirement: Agent board inspection
The gateway SHALL support bounded read-only project inspection using the running agent's own GitHub App.
#### Scenario: Board check
- **WHEN** an authorized agent checks an organization project
- **THEN** the gateway uses a fixed query and returns project data without credentials
#### Scenario: Invalid identity
- **WHEN** no live assigned agent owns the session
- **THEN** the gateway refuses access before requesting GitHub data
### Requirement: Recovery notification guidance
The gateway SHALL direct agents to keep notification messages concise and safe for a lock screen.
#### Scenario: An agent reports a blocker
- **WHEN** an agent reads the notification message instructions
- **THEN** the instructions request one short sentence and keep IDs, paths and logs in the thread
