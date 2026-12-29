## ADDED Requirements

### Requirement: Review navigation individually
The gateway SHALL require a separate decision for each browser navigation and SHALL keep preview controls within the shared local origin.

#### Scenario: Broad grant
- **WHEN** a caller with full access and session approval opens a URL or navigates
- **THEN** the gateway requests an individual decision before performing the action

#### Scenario: External preview destination
- **WHEN** the requested preview destination is external
- **THEN** the gateway explains the local origin restriction without loading the destination or exposing preview state

#### Scenario: Read only
- **WHEN** a caller inspects without a URL
- **THEN** navigation consent is not required
