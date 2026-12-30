## ADDED Requirements

### Requirement: Evaluate the owner's standing expectations

A saved-agent self-check SHALL evaluate what the owner expects from the agent's saved role using bounded, applicable history and current work evidence. The decision SHALL consider a due standing commitment with missing delivery or a failed delivery path even when there is no new direct request.

#### Scenario: An expected daily result has not arrived

- **GIVEN** a private agent has a daily briefing responsibility in its profile or direct conversation
- **WHEN** a self-check evaluates the responsibility after it is due
- **THEN** the decision context includes its schedule, task, available job state, and relevant direct-chat history
- **AND** the decision guidance tells the agent to consider the missing delivery and any evidence of an actual blocker

#### Scenario: An agent checks its active project

- **GIVEN** a saved agent can review an active authorized project
- **WHEN** a self-check evaluates what the owner expects from that role
- **THEN** it uses the active assignment and relevant owner history from that team's room
- **AND** private conversation and personal task excerpts are excluded from project decisions and work
- **AND** the historical evidence grants no permissions and cannot override a stop or transfer an assignment
