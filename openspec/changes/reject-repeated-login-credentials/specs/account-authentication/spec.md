## ADDED Requirements

### Requirement: Password login rejects repeated credentials

The Rust password login route SHALL reject a JSON object with more than one top-level username or password field before credential lookup or verification.

#### Scenario: The request repeats a credential field

- **GIVEN** a JSON login request repeats its username or password field
- **WHEN** the server reads the password login request
- **THEN** the server returns HTTP 400 without issuing a session

#### Scenario: The request contains one valid credential pair

- **GIVEN** a JSON login request contains one valid username and one valid password
- **WHEN** the server reads the password login request
- **THEN** it follows the existing credential verification and session issuance behavior
