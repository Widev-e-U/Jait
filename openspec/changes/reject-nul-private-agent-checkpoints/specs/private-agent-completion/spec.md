## ADDED Requirements

### Requirement: Preserve private agent state on embedded NUL

The private responsibility runner SHALL reject provider results and checkpoints containing an embedded NUL before writing a reply.

#### Scenario: An otherwise valid reply has a NUL in its result or checkpoint

- **GIVEN** a private agent has a saved result and checkpoint
- **WHEN** a provider reply includes a NUL in either field
- **THEN** the work follows the existing retry path and its previous result, checkpoint and revision remain intact

#### Scenario: A valid reply contains ordinary multiline Unicode text

- **WHEN** a private agent receives a valid result and checkpoint with newlines and Unicode characters
- **THEN** the existing reply validation can accept and persist both fields
