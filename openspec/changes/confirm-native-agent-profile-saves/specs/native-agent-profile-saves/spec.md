## ADDED Requirements

### Requirement: Confirm an authorized agent profile save

The Rust gateway SHALL report a successful saved-agent profile creation or update only after one authorized profile write, confirmation of the resulting row and a successful commit. An unconfirmed write SHALL leave the previous profile and related execution state intact and return a failure without exposing private profile data or storage details.

#### Scenario: An insert does not take effect

- **WHEN** an authorized profile creation reaches the store and the insert writes no row
- **THEN** return a save failure without a profile or change notification
- **AND** allow a subsequent authorized retry to create the requested profile once

#### Scenario: A profile update is skipped or rewritten

- **WHEN** the database skips an authorized update or stores a different profile before commit
- **THEN** preserve the previous profile and any related Plan Run state
- **AND** withhold the success response and profile change notification

#### Scenario: The authenticated owner saves an authorized profile

- **WHEN** an owner creates or updates a profile within existing provider and reporting-line rules
- **THEN** confirm the stored profile and owner after schedule reconciliation and before commit
- **AND** return the usual success response after commit while preserving the existing scheduling controls

#### Scenario: Another owner attempts to modify a profile

- **WHEN** an authenticated user names an existing profile they do not own
- **THEN** return the existing denial and leave its profile, relationships and execution state unchanged
