## ADDED Requirements

### Requirement: Require an explicit authority in node gateway URLs

The Rust node connector SHALL reject a gateway address containing a missing authority or user-info marker before choosing a credential destination.

#### Scenario: An explicit gateway address is malformed

- **GIVEN** a gateway address has an empty authority or an authority containing an empty user-info marker
- **WHEN** the node command is started with that address
- **THEN** it rejects the address before preparing state or attempting sign-in

#### Scenario: An at sign is part of the gateway path

- **GIVEN** a valid gateway address has an at sign in its path
- **WHEN** the node command parses the address
- **THEN** it keeps the path and normalizes it under the existing gateway URL rules
