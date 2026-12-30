## ADDED Requirements
### Requirement: Private pending plans
The Rust gateway SHALL prevent storage of successful pending plan reads and preserve ownership checks.
#### Scenario: Owner reads a pending plan
- **WHEN** an authenticated owner requests their pending session plan
- **THEN** the gateway returns the existing plan with status 200 and Cache-Control: private, no-store
#### Scenario: Another user requests the pending plan
- **WHEN** an authenticated non-owner requests that same plan
- **THEN** the gateway returns 404 without the plan
#### Scenario: Plan is absent
- **WHEN** the owner requests a session with no pending plan
- **THEN** the gateway returns 404
