## ADDED Requirements

### Requirement: Paired project policy refusal
The paired browser SHALL return the fixed SOURCE_RESTRICTED response when the gateway denies a read under source policy.

#### Scenario: Restricted or unverifiable source
- **WHEN** device dispatch fails with either source policy reason
- **THEN** the browser receives HTTP 403 without the internal reason

#### Scenario: Other failures
- **WHEN** the device lacks permission or returns an unrelated error
- **THEN** the browser retains the existing permission or masked remote failure response respectively
