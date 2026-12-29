## ADDED Requirements

### Requirement: Recover a failed self-check decision

A profile self-check SHALL use the configured System One deadline or its background default. If System One fails and the check is still current, the gateway SHALL try the saved agent model once for a decision without tools.

#### Scenario: The saved model can decide

- **WHEN** System One fails and the profile and review are current
- **THEN** the gateway asks the profile's saved model for one supported choice
- **AND** an idle choice records an outcome without starting a thread
- **AND** any proposed work still passes normal admission checks

#### Scenario: State changes before the fallback

- **WHEN** the profile, review or assignment changes or the check is cancelled before the saved model is called
- **THEN** the check ends without requesting a new decision or starting work

#### Scenario: Neither model can decide

- **WHEN** the saved model also fails or returns an unsupported choice
- **THEN** the gateway records a failed check without starting work
