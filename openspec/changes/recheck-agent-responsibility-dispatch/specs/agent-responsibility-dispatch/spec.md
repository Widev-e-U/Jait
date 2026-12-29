## ADDED Requirements

### Requirement: Recheck responsibility authority before private model submission

The Rust gateway SHALL check current authority and evidence for a claimed saved-agent responsibility after waiting for provider settings and before giving the prompt to the provider. It SHALL preserve the existing cancellation, budget and settlement checks.

#### Scenario: Permission changes during setup

- **WHEN** an agent pauses, its grant ends, its claim expires or a newer generation supersedes the claim while model settings are pending
- **THEN** withhold the private prompt and record no successful result or delegated question for the stale work

#### Scenario: Evidence changes or a check fails

- **WHEN** the original source evidence changes, a required lookup fails or the runner stops during setup
- **THEN** make no provider request and disclose no private evidence in the error

#### Scenario: An authorized responsibility remains current

- **WHEN** settings are available and the original work, authority and evidence remain current
- **THEN** submit the authorized prompt once through the configured provider
- **AND** keep cancellation and current-state checks in force before saving any answer
