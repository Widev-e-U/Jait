## ADDED Requirements
### Requirement: Concise notification content
The gateway SHALL request direct, contextual notifications and avoid scripted greetings and apologies.
#### Scenario: An Agent needs help
- **WHEN** a blocker requires intervention
- **THEN** instructions request the blocker and the necessary next step without a salutation
#### Scenario: An ordinary reply arrives
- **WHEN** a reply has a readable preview
- **THEN** its content supplies the headline without a generic heading or repeated body
#### Scenario: A turn fails
- **WHEN** a provider reports an error
- **THEN** the alert directs the reader to Chat without exposing diagnostics
