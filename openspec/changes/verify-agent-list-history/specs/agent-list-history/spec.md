## ADDED Requirements
### Requirement: Agent list history follows current ownership
The authenticated agent list SHALL return at most the ten newest live checks for the requesting owner and agent, ignoring saved history.

#### Scenario: Another owner has a newer check
- **GIVEN** a profile with saved history, twelve owner checks and a newer foreign check
- **WHEN** the owner lists agents
- **THEN** the response contains exactly the ten newest owner checks in descending order
- **AND** the other account cannot list the profile
