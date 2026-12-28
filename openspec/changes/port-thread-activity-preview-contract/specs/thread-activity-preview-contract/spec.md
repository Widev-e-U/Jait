## ADDED Requirements

### Requirement: Preserve the optional thread activity preview marker

The Rust thread activity wire type SHALL preserve an optional boolean field named `detailsDeferred`.

#### Scenario: An activity omits the marker

- **WHEN** a thread activity without `detailsDeferred` is decoded and encoded again
- **THEN** the resulting activity omits `detailsDeferred`

#### Scenario: An activity supplies the marker

- **WHEN** a thread activity supplies `detailsDeferred` as `true` or `false`
- **THEN** the resulting activity preserves that boolean value

#### Scenario: An activity supplies an invalid marker

- **WHEN** a thread activity supplies `detailsDeferred` as null or another non-boolean value
- **THEN** typed decoding rejects the activity
