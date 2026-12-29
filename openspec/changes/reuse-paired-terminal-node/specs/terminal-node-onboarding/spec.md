## ADDED Requirements

### Requirement: Reuse saved device pairing for terminal chat

The interactive launcher SHALL reuse an existing node credential for the selected gateway and device when launching terminal chat without a browser pairing. It SHALL authenticate chat separately.

#### Scenario: An existing account-paired node reconnects after a gateway upgrade

- **WHEN** the user launches `jait` with a saved node credential and a valid account session on a gateway that now supports browser pairing
- **THEN** the terminal reconnects and opens chat in the trusted folder without sending a pairing request or prompting for approval

#### Scenario: Chat requires sign-in

- **WHEN** a node already has its device credential but lacks a valid account session and has no browser approval
- **THEN** the launcher asks for terminal sign-in and preserves folder trust checks without requesting a new device approval

#### Scenario: A browser-approved node returns

- **WHEN** the matching saved browser approval is accepted by the gateway
- **THEN** the launcher keeps chat scoped to that device without requesting new approval

#### Scenario: Pairing is required

- **WHEN** an interactive user has no matching device credential, explicitly requests pairing, or the gateway rejects a saved browser approval
- **THEN** the existing browser approval flow remains available without treating a stale device credential as authorization
