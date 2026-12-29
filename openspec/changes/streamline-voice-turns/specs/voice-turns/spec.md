## ADDED Requirements

### Requirement: Respond to a spoken request without a setup choice

Jait SHALL start ordinary Realtime sessions with prompt, interruptible
semantic turn detection and SHALL handle the first request directly.

#### Scenario: An ordinary Realtime call begins
- **WHEN** neither a user nor an operator has set timing overrides
- **THEN** the gateway uses semantic turn detection with high eagerness, automatic replies and interruptions enabled
- **AND** the opening instruction skips an unsolicited greeting and addresses the request

#### Scenario: The user changes the voice
- **WHEN** the user opens Voice settings
- **THEN** the form has no end-of-turn or response-timing selector
- **AND** changing the model or voice still works without changing unrelated stored settings

#### Scenario: An installation already manages turn detection
- **WHEN** a caller has an existing supported timing override
- **THEN** the gateway respects that override and the established precedence
