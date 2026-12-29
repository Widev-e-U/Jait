## ADDED Requirements

### Requirement: Recover a retained tool attempt by its exact chat reference

The gateway SHALL let an authorized conversation tool read an exact retained tool attempt using its chat, message and call identities. It SHALL preserve execution scope, report unavailable detail and leave the underlying workflow untouched.

#### Scenario: An older attempt is outside the recent history window

- **GIVEN** a recovered conversation has a reference to a retained tool attempt
- **WHEN** an authorized caller follows the reference after the source message has left the recent history window
- **THEN** return the selected attempt's permitted details with its retained outcome
- **AND** keep an earlier failed attempt distinct from a later successful one

#### Scenario: The exact tool attempt cannot be recovered

- **WHEN** the selected chat, message or call is missing, mismatched or outside the caller's authority
- **THEN** report that the attempt is unavailable without revealing details from the other chat or owner
- **AND** perform no new tool execution
