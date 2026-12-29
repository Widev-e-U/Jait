## ADDED Requirements

### Requirement: Discard incomplete private agent completions

The gateway SHALL reject a private agent reply marked filtered or token-limited before returning text to the caller that can persist a result or checkpoint.

#### Scenario: An incomplete reply contains valid result JSON

- **GIVEN** a private agent requests a provider completion
- **WHEN** the provider supplies valid result JSON with a filtered or token-limited finish reason
- **THEN** the private completion returns an error before exposing the result

#### Scenario: A compatible reply contains a result

- **GIVEN** a private agent requests a provider completion
- **WHEN** the provider supplies a result with an ordinary stop or without a finish reason
- **THEN** the private completion returns its text
