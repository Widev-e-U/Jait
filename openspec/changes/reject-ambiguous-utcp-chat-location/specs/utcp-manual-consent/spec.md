## ADDED Requirements

### Requirement: UTCP manual consent requires unambiguous stored chat metadata

The Rust gateway SHALL reject UTCP manual staging and locked validation when the active owner's stored chat metadata contains repeated decoded keys in a JSON object.

#### Scenario: An earlier remote selection is hidden by a later local value

- **GIVEN** an active owner chat with a repeated nodeId, chat or nested chat.nodeId key, including an escaped spelling
- **WHEN** the owner proposes a local manual
- **THEN** the gateway rejects staging without publishing a request or changing the manual

#### Scenario: Metadata becomes ambiguous after approval

- **WHEN** an owner approves a local proposal once and the stored metadata gains a repeated key while the request waits for the document lock
- **THEN** the gateway rejects the candidate under the lock, releases the lock and leaves no pending request or document change

#### Scenario: Separate objects have the same key

- **WHEN** an active local owner chat has unique keys in each object and the owner approves the exact proposal once
- **THEN** validation can return the guarded preview while the public manual writer stays disabled
