## ADDED Requirements

### Requirement: Name new chats reliably
The web client SHALL request a title for a suggestion or upload as well as a typed prompt. Rust SHALL reject unusable generated placeholders and preserve intentional names.

#### Scenario: Start from a suggestion
- **WHEN** a suggestion starts an unnamed chat
- **THEN** its visible text is submitted for naming

#### Scenario: Recover a missed title
- **WHEN** an owner opens an idle placeholder chat with complete history and no pending title
- **THEN** a bounded label from the first visible user message can replace the placeholder locally without a provider call

#### Scenario: Concurrent rename
- **WHEN** a manual name wins before an automatic update
- **THEN** the manual name survives

### Requirement: Reveal automatic titles
Chat history SHALL progressively reveal a new automatic name while retaining its full accessible text.

#### Scenario: Read a new name
- **WHEN** a mounted placeholder row receives an automatic title
- **THEN** the name appears in short steps unless reduced motion is requested

#### Scenario: Browse existing chats
- **WHEN** an existing name loads or a user renames a chat
- **THEN** the whole title displays immediately
