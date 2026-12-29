## ADDED Requirements

### Requirement: Require an unambiguous node sign-in token

The Rust node command SHALL accept a sign-in response only when it contains one valid access token field.

#### Scenario: An access token field is repeated

- **GIVEN** a successful sign-in response contains two access token fields
- **WHEN** the Rust node command reads the response
- **THEN** it reports an invalid access token without using or printing either value

#### Scenario: A single access token is accompanied by metadata

- **GIVEN** a successful sign-in response has one valid access token and unrelated metadata
- **WHEN** the Rust node command reads the response
- **THEN** it uses the access token under the existing admission rules
