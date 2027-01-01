## ADDED Requirements

### Requirement: Recover loaded history
The gateway SHALL retry loaded encrypted events only for the authorized owner and report aggregate progress without secrets.

#### Scenario: Authorized retry
- **WHEN** an opted-in owner requests recovery
- **THEN** the gateway checks backup metadata, retries local keys and reports remaining encrypted events even if the backup check fails

#### Scenario: Disabled access
- **WHEN** assistant access is disabled
- **THEN** the gateway denies recovery before any request

#### Scenario: Legacy adapter receives recovery
- **WHEN** the TypeScript reference adapter receives a recovery command
- **THEN** it reports that the Rust gateway is required without reading room messages
