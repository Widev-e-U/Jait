## ADDED Requirements

### Requirement: Unbound team delivery reply integrity

A native unbound team assignment SHALL reject replies containing an embedded NUL before saving reply content.

#### Scenario: An unbound assignment receives a malformed reply

- **WHEN** a completion for an unbound team assignment contains an embedded NUL
- **THEN** the gateway uses its failed-delivery path
- **AND** no reply content is added to the room or thread transcript

#### Scenario: An unbound assignment receives ordinary Unicode text

- **WHEN** a completion returns multiline Unicode without a NUL
- **THEN** the assignment can complete and publish the reply
- **AND** the thread has no working directory or provider session
