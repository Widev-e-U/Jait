## ADDED Requirements

### Requirement: Restrict the corpus before ranking

Native chat memory search SHALL rank and limit only currently authorized records. Contact entries SHALL require the same owner. Project entries SHALL require the same project and either the same owner or an active explicitly shared source and current project access. Missing, unknown and unresolvable origins SHALL grant no access.

#### Scenario: An unrelated record would win the ranking

- **WHEN** an exact match belongs to another user or project and an allowed match ranks lower with a limit of one
- **THEN** return the permitted match without disclosing any other record or source identifier

#### Scenario: Owner preferences and project sharing have different scopes

- **WHEN** an owner changes projects or a different user shares a project chat
- **THEN** the owner's own contact preferences remain available across projects and the shared project entry is readable only within that project
- **AND** private entries remain hidden and revocation prevents subsequent retrieval

#### Scenario: A source has no project identifier

- **WHEN** project memories originate in chats without registered projects
- **THEN** match only owned chat sources with the same stored path, including an absent path
- **AND** exclude missing sources, unrelated paths and unknown scopes

### Requirement: Keep changes within the current owner's scope

Native memory operations SHALL validate the active caller and project binding in the database transaction. Saving, replacement, expiration cleanup and forgetting SHALL affect only the owner's authorized entries. Consent and existing tool restrictions SHALL continue to apply.

#### Scenario: Similar content exists outside the writable scope

- **WHEN** the caller saves text matching a private, shared read-only or unrelated project entry
- **THEN** preserve that entry and attribute the permitted save to the actual caller session
- **AND** subsequent permitted replacement retains the saved entry's ID

#### Scenario: A submitted identifier is unavailable

- **WHEN** a caller requests deletion of a foreign, shared read-only, unresolvable or unrelated project entry
- **THEN** return the same result as a missing ID and preserve the underlying record
- **AND** a permitted single-entry deletion removes only that entry

#### Scenario: Authority changes before execution

- **WHEN** a queued operation reaches storage after the caller was archived, removed, reassigned or moved to another project
- **THEN** release no content and perform no save, cleanup or deletion

#### Scenario: Expired data spans projects

- **WHEN** a search encounters expired rows in separate projects
- **THEN** exclude expired data and leave out-of-scope rows untouched

#### Scenario: An agent's paired provider loses access to memory

- **WHEN** an active profile changes from unrestricted tools to a list containing only file.read
- **THEN** reject the previous scope and resolve a current supervised scope bound to the same consent session
- **AND** deny memory.search, memory.save, memory.forget and gateway-local file.read while preserving the built-in todo tool
- **AND** a paused or deleted profile cannot obtain a scope or keep its prior grant
