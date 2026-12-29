## ADDED Requirements

### Requirement: Readable model selection
The CLI SHALL show model names while retaining exact model identifiers internally.

#### Scenario: Select a routed model
- **WHEN** a terminal user selects a model whose ID includes a provider and instance
- **THEN** the picker and status show its name and the original ID is sent and saved

#### Scenario: Resume with a routed model
- **WHEN** only a saved Jait model identifier is available
- **THEN** the terminal shows the decoded model name as safe text

### Requirement: Remote chat for an existing account pairing
The gateway SHALL support the scoped terminal API for an authenticated owner with a valid matching paired device credential.

#### Scenario: Return to a trusted project
- **WHEN** an account-paired terminal connects to a supporting gateway and opens a trusted folder
- **THEN** a message streams through supervised terminal chat on the paired device without another browser approval

#### Scenario: Device access is invalid
- **WHEN** an account presents an invalid, revoked or differently owned node credential
- **THEN** the scoped request is denied and no local project execution is substituted

#### Scenario: Existing sign-in flows
- **WHEN** browser approval is used or an older gateway lacks scoped account support
- **THEN** the terminal retains its corresponding sign-in behavior
