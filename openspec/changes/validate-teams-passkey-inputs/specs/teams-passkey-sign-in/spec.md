## ADDED Requirements

### Requirement: Validate Teams passkey requests before flow lookup

The gateway SHALL authenticate the caller and accept only an unambiguous UTC sign-in timestamp with an optional valid reference ID. Invalid requests SHALL return the existing invalid sign-in error with no-store.

#### Scenario: An invalid request is submitted

- **WHEN** a caller supplies a numeric offset, impossible date, out-of-range time, malformed UUID, null reference, extra key or duplicate field
- **THEN** the gateway rejects it before opening a passkey or looking up a secret

#### Scenario: A valid request names a closed flow

- **WHEN** an authenticated caller submits a supported timestamp and optional UUID with no active matching flow
- **THEN** the handler preserves the existing closed response and cache policy

#### Scenario: An active flow is selected

- **WHEN** the owner uses the original timestamp for a live sign-in
- **THEN** the existing secret ownership checks, missing-reference response and supported sign-in result remain in effect

#### Scenario: Authentication is missing

- **WHEN** an unsigned caller submits passkey input
- **THEN** authentication fails before input validation
