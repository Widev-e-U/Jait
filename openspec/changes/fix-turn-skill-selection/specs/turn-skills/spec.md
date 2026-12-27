## ADDED Requirements
### Requirement: Skill discovery
The composer SHALL offer every available matching skill.
#### Scenario: Large registry
- **WHEN** a user types slash with 25 enabled skills
- **THEN** all 25 appear in the scrollable list
### Requirement: Intentional turn selection
The gateway SHALL reserve goal-driven-work for explicit invocation and skip automatic restart instructions.
#### Scenario: Restart
- **WHEN** the gateway sends its recovery prompt
- **THEN** no new skill loads
#### Scenario: Ranking failure
- **WHEN** System One fails with a relevance threshold
- **THEN** explicit commands still load and unscored candidates do not
#### Scenario: Ordinary task
- **WHEN** a task mentions goals without invoking the command
- **THEN** goal-driven-work is omitted
