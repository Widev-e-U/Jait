## ADDED Requirements

### Requirement: Offline persona tests verify provider visibility

The offline gateway tests SHALL distinguish a configured provider from a provider that would require a connected account. Only the two positive cases SHALL receive the fixture registration.

#### Scenario: An account is absent

- **WHEN** an owner saves a profile selecting an unavailable provider
- **THEN** the gateway rejects the save with the existing invalid-profile response
- **AND** the owner has no saved profile

#### Scenario: An isolated test registers the expected provider

- **WHEN** the owner saves the same profile with the inert provider registered
- **THEN** chat creation and team room access reach the original ownership assertions
- **AND** the foreign user gains no access to the profile or its chats
