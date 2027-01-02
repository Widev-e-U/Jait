## ADDED Requirements

### Requirement: Worker session records cannot own UTCP manual approval

The gateway SHALL exclude a worker execution from individual UTCP manual consent even when its active local session belongs to the authenticated gateway owner.

#### Scenario: An active worker uses the owner's identity

- **GIVEN** a reserved worker session and a valid manual for the installation owner
- **WHEN** a caller presents that session with either an agent or user origin in guarded or full access mode
- **THEN** the gateway rejects staging before publishing a pending decision
- **AND** the stored manual remains unchanged

#### Scenario: An owner opens the same proposal in an interactive chat

- **WHEN** the owner uses an active local chat to approve the proposal once
- **THEN** the guarded candidate matches the exact preview and the decision cannot be reused
- **AND** the gateway leaves the manual file unchanged and the public writer unavailable
