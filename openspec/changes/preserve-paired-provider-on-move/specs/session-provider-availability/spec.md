## ADDED Requirements

### Requirement: Paired provider selection is owner scoped

A chat move SHALL keep a saved paired account only when the signed-in owner moves to that account's device and its current authenticated registration advertises the provider type. Selection SHALL convey no permission to launch.

#### Scenario: An owner moves to the correct device

- **WHEN** an active account belongs to the owner and matches the destination registration and capability
- **THEN** the gateway SHALL keep the selected account and existing model choices even though local launch is unavailable

#### Scenario: The account or destination is unavailable

- **WHEN** the account is fenced, belongs to another user, targets a different device, lacks a matching capability or the device credential was revoked
- **THEN** the move SHALL fall back to Jait and preserve saved model choices

#### Scenario: A device advertises a foreign account ID

- **WHEN** a node advertises a string identical to a registered private account ID hidden from the user
- **THEN** the gateway SHALL refuse to select that account as a generic provider
- **AND** ordinary unregistered provider names SHALL still work on authorized devices that advertise them
