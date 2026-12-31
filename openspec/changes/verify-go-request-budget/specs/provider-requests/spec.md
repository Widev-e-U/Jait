## ADDED Requirements

### Requirement: Bound translated OpenCode Go requests
The adapter SHALL enforce the configured byte limit after translation and before transport.

#### Scenario: Translated body fits exactly
- **WHEN** the translated body equals the limit and the raw body is smaller
- **THEN** the transport receives the translated request once

#### Scenario: Translation exceeds the limit
- **WHEN** the translated body is one byte over the limit and the raw body fits
- **THEN** the adapter returns a limit error without calling transport
