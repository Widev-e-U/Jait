## ADDED Requirements

### Requirement: Show an unambiguous proposed manual address

The gateway SHALL reject a proposed manual address containing literal whitespace, Unicode control or format characters, or backslashes before requesting consent.

#### Scenario: An address can change when parsed or displayed

- **GIVEN** the authenticated gateway owner in an active local chat
- **WHEN** a proposed address contains a literal space, a tab, a direction override or a backslash
- **THEN** the gateway creates no pending decision or manual file

#### Scenario: An owner proposes a plainly encoded address

- **GIVEN** an ordinary allowed loopback URL or an allowed URL with a percent-encoded space
- **WHEN** the owner reviews and individually approves the request
- **THEN** the preview and guarded candidate contain the exact same address
- **AND** the staging operation publishes no manual and exposes no write tool
