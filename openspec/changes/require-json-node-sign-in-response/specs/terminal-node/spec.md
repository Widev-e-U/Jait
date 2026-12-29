## ADDED Requirements

### Requirement: Require JSON for a node sign-in token

The Rust node connector SHALL read a sign-in token only from a successful HTTP response with one application/json content type.

#### Scenario: The successful response has a different or ambiguous content type

- **GIVEN** a successful login response contains token-shaped JSON but its declared content type is missing, different, or repeated
- **WHEN** the node command handles the response
- **THEN** it reports the existing invalid-token diagnostic before reading the token

#### Scenario: The successful response identifies its JSON body

- **GIVEN** a successful login response declares application/json with optional media type parameters and supplies a valid token
- **WHEN** the node command handles the response
- **THEN** it accepts the token under the existing validation rules
