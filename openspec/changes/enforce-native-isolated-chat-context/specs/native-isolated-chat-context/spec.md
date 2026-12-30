## ADDED Requirements

### Requirement: Persist an owner's isolated Chat choice

The Rust gateway SHALL persist the owner's explicit isolated choice when creating a Chat. Its turns SHALL use the inputs supplied in that Chat and its own transcript with the existing authorization checks. Earlier Chat histories and their saved memories SHALL be excluded from native context assembly and retrieval for the isolated Chat.

#### Scenario: An owner starts and reopens an isolated Chat

- **GIVEN** the owner has a prior Chat and saved memories in the same project
- **WHEN** the owner starts an isolated Chat and later reopens it or changes providers
- **THEN** the gateway uses the conversation saved in that isolated Chat when assembling another turn
- **AND** earlier Chat histories and their saved memories remain outside its context and native lookups

### Requirement: Keep isolated history within its owning Chat

The gateway SHALL keep isolated Chat contents, summaries and tool evidence outside other Chats and agent work. The boundary SHALL apply to search, exact retrieval and previews before disclosing or copying content.

#### Scenario: A different Chat asks for an isolated answer

- **GIVEN** an isolated Chat has saved messages, queued input and retained tool evidence
- **WHEN** a different Chat of the same owner or a saved agent searches for its content, requests its status, or supplies exact message and tool identifiers
- **THEN** the gateway returns no isolated content or derived evidence

#### Scenario: The owner opens the isolated Chat directly

- **WHEN** the authenticated owner reopens the isolated Chat
- **THEN** its history and current state are available through the normal owner routes
- **AND** a different project member is denied access even when their general project access is valid

#### Scenario: An operation would publish or copy isolated history

- **WHEN** an existing share, fork or snapshot operation would publish isolated history to a project or a different conversation
- **THEN** reject that publication or copy before writing a recipient record

### Requirement: Keep isolated evidence out of shared records

The Rust gateway SHALL exclude isolated Chat content from memory, summaries or project skill evidence made available to other Chats or agents. Derived readers SHALL check the source's isolation before providing the derived content.

#### Scenario: Derived content refers to an isolated Chat

- **WHEN** an operation would save or read a shared memory or skill proposal derived from an isolated Chat
- **THEN** the gateway preserves the isolation and excludes the derived record from other callers

#### Scenario: An ordinary Chat uses existing sharing and retrieval

- **WHEN** an ordinary Chat reads authorized history or shares it with its project
- **THEN** the gateway applies the existing access rules
- **AND** an unauthorized caller receives no content
