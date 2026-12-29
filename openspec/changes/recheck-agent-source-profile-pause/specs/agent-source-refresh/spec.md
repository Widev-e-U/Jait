## ADDED Requirements

### Requirement: Recheck profile pause before saving a source refresh

The native gateway SHALL discard a source refresh before persisting events or cursor state when no active source registration has an unpaused profile.

#### Scenario: An agent pauses during an inbox refresh

- **GIVEN** an active inbox registration and an existing cursor
- **WHEN** its profile pauses before the refresh attempts to persist
- **THEN** the gateway discards the refresh without updating the cursor or recording events
- **AND** a later refresh can persist after the profile resumes
