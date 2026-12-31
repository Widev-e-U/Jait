## ADDED Requirements

### Requirement: Require email draft inventory evidence
The inventory check SHALL require exactly one client-only POST /api/email/draft and its native ownership test.

#### Scenario: Draft operation is mapped
- **WHEN** the inventory lists the web draft request
- **THEN** the Rust email ownership binary test and native-tested status are required

#### Scenario: Mapping is lost or duplicated
- **WHEN** the method is missing, duplicated or loses the ownership test
- **THEN** the inventory check fails
