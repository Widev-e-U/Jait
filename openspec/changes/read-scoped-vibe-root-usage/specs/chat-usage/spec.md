## ADDED Requirements

### Requirement: Scoped native Vibe journal usage

The native gateway SHALL use bounded, turn-local root journal counts for eligible saved Vibe accounts when a successful ACP prompt omits valid token counts.

#### Scenario: Prompt omits counts

- **GIVEN** a saved Linux Vibe account uses the default journal and a valid ACP session ID
- **WHEN** a successful prompt without protocol counts appends complete action records
- **THEN** the gateway uses valid newly recorded counts once per action ID

#### Scenario: Prompt reports counts

- **WHEN** successful ACP prompt usage contains valid counts
- **THEN** those counts take precedence over the journal

#### Scenario: Journal cannot be read within scope

- **WHEN** the session path is invalid or a journal file is linked, oversized, malformed or incomplete
- **THEN** the gateway omits the affected data and completes the prompt normally
