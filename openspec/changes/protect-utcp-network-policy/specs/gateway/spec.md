## ADDED Requirements

### Requirement: Preserve saved private-network policy during plain manual staging

The gateway SHALL reject a plain replacement when the matching saved manual has allowPrivateNetwork other than absent or boolean false and SHALL bind approval to the unchanged stored row.

#### Scenario: An existing grant or malformed policy is present

- **WHEN** the matching row contains true, null, a number, a string, an array or an object for allowPrivateNetwork
- **THEN** reject staging before consent and leave the file unchanged

#### Scenario: Policy changes during the lock wait

- **WHEN** the saved flag changes after one-time approval and before lock admission, including between absence and false
- **THEN** reject the candidate under the lock without saving or connecting

#### Scenario: An unchanged plain target qualifies

- **WHEN** the authenticated owner individually approves an otherwise valid target with absent or false policy and an unrelated manual permits private access
- **THEN** allow only the validated staging candidate and leave stored bytes untouched
