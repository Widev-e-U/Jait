## ADDED Requirements

### Requirement: Project tools follow an active assignment
A local provider performing an assigned project self-check SHALL receive the enabled project tools for its admitted workspace with the existing runtime mode, consent source and tool restrictions.

#### Scenario: An assigned provider needs the project terminal
- **WHEN** a local provider begins an admitted self-check for its own open milestone
- **THEN** its guidance and tool catalogs agree on the available Jait project terminal, project files and team tools
- **AND** calls use the bound workspace and the existing consent policy

#### Scenario: A turn lacks project authority
- **WHEN** the turn is private, unassigned, tool-limited, asking a question or using an ordinary handoff
- **THEN** it gains no additional tools through this path

#### Scenario: The assignment changes during a turn
- **WHEN** the owner pauses work, changes the grant, moves the project, stops the thread or reassigns the milestone
- **THEN** the previous binding no longer allows discovery or execution, including after a pending consent decision

#### Scenario: The provider asks for personal tools
- **WHEN** an assigned self-check requests unrelated personal chat tools, account settings, saved loops or private attachments
- **THEN** the project binding grants none of those capabilities

### Requirement: Compare the two inspection paths
The profile contract SHALL check the data and service calls involved in inspecting a single agent.

#### Scenario: The owner reads an agent
- **WHEN** a caller uses read-only inspection for an owned profile
- **THEN** the result includes the owner's recent outcomes and the fixture checks the profile and owner arguments

#### Scenario: No visible individual profile
- **WHEN** a caller lists profiles or requests another owner's profile
- **THEN** the service does not look up any history
