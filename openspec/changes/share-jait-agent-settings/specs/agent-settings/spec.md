## ADDED Requirements
### Requirement: Shared agent settings
Saved agents SHALL use enabled Jait skills and tools subject to runtime authority and consent.
#### Scenario: Existing agent
- **WHEN** a profile contains old skill and tool selections
- **THEN** those selections no longer constrain new work
- **AND** a saved-agent Chat or Thread selects from enabled Jait skills even if the stored row still carries legacy skill fields

#### Scenario: An agent starts new team or scheduled work

- **GIVEN** an eligible saved agent has legacy skill selections in its stored profile
- **WHEN** team delivery or a scheduled check creates a new Thread
- **THEN** the Thread uses the current enabled skills without inheriting those legacy selections as pins
#### Scenario: Editing agents
- **WHEN** a user creates or edits an agent
- **THEN** no skill or tool picker appears

#### Scenario: An account or task limits inherited settings

- **GIVEN** a saved agent inherits the enabled Jait tools and skills
- **WHEN** a Plan Run admits a task for the agent or a Thread pins skills
- **THEN** apply the approved tool and path claims or skill pins within the current account settings
- **AND** keep account-disabled tools and skills unavailable and enforce the existing consent checks

#### Scenario: A previously admitted Plan Run resumes after the profile migration

- **GIVEN** the run recorded both a legacy profile tool selection and an approved task tool list
- **WHEN** the current owner's matching saved agent is eligible to dispatch after profile settings are migrated
- **THEN** keep the run eligible with its recorded task tools and claims
- **AND** refuse dispatch when the profile owner, paused state, saved instructions or provider no longer satisfies admission
