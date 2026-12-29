## ADDED Requirements

### Requirement: Verify project activity recipient uniqueness

The Project Service source review SHALL verify activity recipient uniqueness for an owner with a stored project membership.

#### Scenario: An active project owner also appears in the membership table

- **WHEN** project activity is published
- **THEN** Rust delivers one event to each authorized client
- **AND** the TypeScript reference includes the owner twice in the recipient list
- **AND** removing the second account's membership excludes that account from later activity
