## ADDED Requirements

### Requirement: Preserve a saved lifetime-agent draft across a gateway restart

The gateway SHALL save an authenticated owner's edited lifetime-agent draft through the normal profile API and retain the saved text and configuration across a restart. A new lifetime-template draft SHALL save with scheduled work paused. Saving the draft SHALL keep existing execution and consent state intact.

#### Scenario: Save an edited template-based draft

- **GIVEN** the owner has a new profile draft with edited lifetime-agent text and the template's scheduled-work pause
- **WHEN** the owner saves the draft
- **THEN** the gateway confirms the stored profile for that owner
- **AND** the job, Thread and consent state is unchanged

#### Scenario: Reload the saved profile after restart

- **GIVEN** the gateway confirmed the edited profile
- **WHEN** the gateway restarts with the same database and the owner lists saved profiles
- **THEN** the list contains the same saved profile, text and configuration
- **AND** the startup self-check records that scheduled work is paused before making a model decision
- **AND** the profile has started no scheduled work and received no additional authority

#### Scenario: Reject access by other callers

- **GIVEN** one account owns the saved profile
- **WHEN** an anonymous caller tries to save it or a different account tries to update it
- **THEN** the gateway rejects the save
- **AND** the other account's profile list excludes it
- **AND** the saved owner profile is intact
