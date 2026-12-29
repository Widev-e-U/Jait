## ADDED Requirements

### Requirement: Explicit native browser approval

The standalone Rust node command SHALL support opt-in browser approval on the selected gateway, with bounded polling and explicit server acknowledgement before credential persistence.

#### Scenario: An owner approves a valid request

- **GIVEN** a user explicitly starts browser approval for a node
- **WHEN** an authenticated gateway user approves the request and node registration succeeds
- **THEN** the terminal may save the acknowledged node credential for reconnect

#### Scenario: Approval fails or stops

- **GIVEN** approval is denied, expires, is cancelled, or returns an ambiguous or malformed response
- **WHEN** the Rust command handles the request
- **THEN** it stops without saving a node credential or printing private credentials
