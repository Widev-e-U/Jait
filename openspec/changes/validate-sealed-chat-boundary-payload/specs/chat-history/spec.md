## ADDED Requirements

### Requirement: Sealed history points to a valid event envelope

Rust SHALL accept a sealed history boundary only if its referenced native event has a JSON object payload and satisfies the existing session and owner checks.

#### Scenario: The boundary event has an invalid envelope

- **GIVEN** an owned handoff points to a native event with malformed JSON or a non-object payload
- **WHEN** Rust checks or applies the history import
- **THEN** Rust rejects the import and leaves the history unchanged

#### Scenario: The boundary event has a valid envelope

- **GIVEN** an owned handoff points to a native event with a valid JSON object payload
- **WHEN** Rust checks or applies the history import
- **THEN** it handles the boundary under the existing import rules
