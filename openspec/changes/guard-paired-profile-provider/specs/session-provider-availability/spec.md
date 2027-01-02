## ADDED Requirements

### Requirement: Private account names remain reserved during paired provider selection
A device capability SHALL NOT authorize selection of an account hidden from the signed-in user for an agent profile or a thread.

#### Scenario: An active device advertises another user's account ID
- **WHEN** a signed-in device owner tries to save an agent or create or update a thread with that account ID
- **THEN** the gateway rejects the same input as for an unavailable provider
- **AND** no rejected selection is stored

#### Scenario: A device offers an unregistered capability
- **WHEN** its owner selects that capability while the device is active
- **THEN** the capability may be selected
- **AND** another user and a device with a revoked credential cannot use that registration
