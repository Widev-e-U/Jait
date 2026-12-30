## ADDED Requirements

### Requirement: Honor an explicit fresh Chat start

The Rust gateway SHALL persist the owner's explicit fresh context choice when creating a Chat. During its first turn the gateway SHALL keep earlier conversations and saved memories out of the model's automatic context and out of native retrieval performed for that turn. The boundary SHALL survive an unsuccessful first turn or a provider change. Existing authorization SHALL apply to all context operations.

#### Scenario: An owner starts a fresh Chat in an existing project

- **GIVEN** the owner has an earlier Chat and saved memories in the project
- **WHEN** the owner creates a fresh Chat there and sends a first message
- **THEN** the gateway uses the new message and its supplied context
- **AND** its automatic context and first-turn native history and memory lookups expose no content from the earlier Chat or saved memories

#### Scenario: An interrupted first turn is retried

- **GIVEN** a fresh Chat has no durably completed answer
- **WHEN** its first turn is retried, recovered after restart, or run with another provider
- **THEN** first-turn native context still excludes earlier conversations and saved memories

#### Scenario: The caller requests another Chat's status during its fresh first turn

- **GIVEN** another owned Chat has queued messages or loop progress and the caller has yet to complete its first fresh answer
- **WHEN** the caller requests the other Chat's status through the native control tool
- **THEN** reject the request before exposing the target title, queued content or loop progress
- **AND** allow a later otherwise eligible status request through the existing review after a durable answer

#### Scenario: An ordinary Chat retains its existing access rules

- **WHEN** a caller creates a Chat without an explicit context choice
- **THEN** ordinary authorized context access remains available
- **AND** a foreign caller still cannot access the Chat

#### Scenario: An unsupported context choice is rejected

- **WHEN** an authenticated caller selects an unsupported context mode
- **THEN** the gateway rejects the request before creating a Chat

### Requirement: Retain a fresh Chat under its ordinary ownership

The Rust gateway SHALL save the fresh Chat's conversation under the same ownership and project access rules as an ordinary Chat. Other authorized Chats MAY retrieve its saved content through their existing access checks.

#### Scenario: The owner saves and reopens a fresh Chat

- **GIVEN** the first answer in a fresh Chat completed durably
- **WHEN** the owner reopens the Chat or an authorized ordinary Chat searches for its already saved content
- **THEN** the corresponding authorized reader can retrieve the saved history
- **AND** a caller without the necessary access cannot retrieve it
