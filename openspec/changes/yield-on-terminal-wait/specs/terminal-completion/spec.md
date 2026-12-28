## ADDED Requirements

### Requirement: External providers yield while blocked
Both external prompts SHALL instruct providers to avoid sleeps and polling while waiting for tracked terminal results.

#### Scenario: Independent work remains
- **WHEN** a terminal yields and another step is ready
- **THEN** the provider is instructed to do that work first

#### Scenario: All remaining steps depend on running commands
- **WHEN** only tracked terminal results can unblock work
- **THEN** the provider is instructed to end the turn and let Jait resume automatically on completion
