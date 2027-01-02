## ADDED Requirements

### Requirement: Keep channel reads private and read-only

The Rust gateway SHALL prevent storage of GET and HEAD replies on the channel list, status and setup routes while preserving authentication, credential redaction and the current pairing.

#### Scenario: An authenticated client requests only the headers

- **GIVEN** a signed-in client and an existing pairing link
- **WHEN** the client requests the list, the channel status or the setup guide using HEAD
- **THEN** the gateway returns the GET status and a private, no-store policy with an empty body
- **AND** subsequent GET requests retain the same pairing link and keep the configured credential hidden

#### Scenario: No login or a missing channel

- **WHEN** a client is signed out or an authenticated client requests a missing channel
- **THEN** the existing authentication or lookup error has a private, no-store policy for both GET and HEAD
- **AND** HEAD returns no body
