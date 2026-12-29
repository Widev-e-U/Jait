## ADDED Requirements

### Requirement: A reset request identifies at most one credit and one operation

The authenticated Rust reset route SHALL reject duplicate decoded top-level idempotencyKey or creditId names before requesting a provider operation. It SHALL preserve the existing request size, string length and account checks.

#### Scenario: An owner submits an ambiguous request

- **WHEN** an owner sends repeated operation keys or credit identifiers, including an escaped spelling or an initial null
- **THEN** the gateway SHALL return HTTP 400 without launching the provider

#### Scenario: A valid request contains nested metadata

- **WHEN** an owner sends a single valid key and credit with nested fields using the same names
- **THEN** the provider SHALL receive the trimmed top-level key and the original top-level credit
- **AND** the route SHALL preserve the provider outcome

#### Scenario: A caller has no authority

- **WHEN** a caller lacks authentication or requests a different user's account
- **THEN** the route SHALL retain the existing sign-in denial or missing-account response and SHALL NOT start a reset
