## ADDED Requirements

### Requirement: Preserve saved discovery fields during replacement
Rust SHALL decline a plain UTCP replacement when the matching saved row contains tools, manual, pendingToolDigest or digest, including null values.

#### Scenario: Discovery data before consent
- **WHEN** a matching owned record contains any excluded discovery field
- **THEN** staging opens no consent request and preserves the file

#### Scenario: Discovery data appears during lock contention
- **WHEN** any excluded field appears while an individually approved replacement waits for the commit lock
- **THEN** validation rejects the replacement under the lock and preserves saved bytes

#### Scenario: Separate manual contains discovery data
- **WHEN** only an unrelated record contains excluded fields
- **THEN** a plain unchanged target remains eligible after individual approval and no write occurs
