## ADDED Requirements

### Requirement: Validate responsibility questions before persistence

The Rust responsibility runner SHALL reject provider outcomes with an embedded NUL in any peer question.

#### Scenario: An outcome mixes valid and malformed questions

- **GIVEN** a responsibility worker receives an outcome with otherwise valid results and peer recipients
- **WHEN** one of its peer questions contains an embedded NUL
- **THEN** the worker saves no child questions or new checkpoint for that outcome

#### Scenario: An authorized peer receives a valid question

- **GIVEN** a responsibility worker receives an outcome for an authorized peer
- **WHEN** the question is valid Unicode text without a NUL
- **THEN** the runner creates the child work under its existing authority checks
