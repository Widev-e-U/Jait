## ADDED Requirements
### Requirement: Outcome focused chat alerts
Chat alerts SHALL emphasize results while preserving blockers and pending work.
#### Scenario: Ordinary reply
- **WHEN** a reply starts with a common first-person completed action
- **THEN** the preview leads with the action and marks any shortening at a word boundary
#### Scenario: Direct Agent
- **WHEN** an Agent summarizes partial work
- **THEN** the prompt requests neutral language and distinguishes pending steps
#### Scenario: Browser details
- **WHEN** the expanded text contains the headline followed by details
- **THEN** the browser shows the headline once and details below
