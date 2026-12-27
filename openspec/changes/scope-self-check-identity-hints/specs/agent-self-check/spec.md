## ADDED Requirements

### Requirement: Respect team tool scope
A self-check SHALL avoid directing a team member to use an excluded identity tool.

#### Scenario: File-only team
- **WHEN** a team member may only read files
- **THEN** the prompt omits GitHub-specific guidance and preserves the credential warning

#### Scenario: Team member with identity access
- **WHEN** the team allows agent.github
- **THEN** the prompt retains the connection test instruction
