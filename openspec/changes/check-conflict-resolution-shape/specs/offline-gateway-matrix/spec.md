## ADDED Requirements

### Requirement: Check the resolution mapping before dispatch
The Rust gateway SHALL reject an array of conflict sides before it dispatches the conflict operation, while retaining ownership checks and the valid map flow.

#### Scenario: An owner submits an array
- **WHEN** an authenticated owner sends a resolution containing an array with one valid side
- **THEN** the gateway returns 400 with the invalid conflict resolution error before preview or approval

#### Scenario: A caller has no repository access
- **WHEN** an unauthenticated caller or another user submits the same list
- **THEN** the gateway returns 401 or 404 respectively without exposing the validation error

#### Scenario: An owner supplies a path
- **WHEN** an owner previews the conflict and selects the incoming version by file name
- **THEN** the existing consent and pushed file checks still pass
