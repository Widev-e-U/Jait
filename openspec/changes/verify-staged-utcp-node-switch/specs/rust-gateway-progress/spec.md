## ADDED Requirements

### Requirement: Recheck the execution node for staged manual consent

The Rust gateway SHALL reject a staged local manual candidate if the active owner chat has moved to a remote node before validation under the document lock.

#### Scenario: An approved local chat changes nodes while queued

- **WHEN** the owner approves once and either nodeId or chat.nodeId changes to a remote node while the request waits for the lock
- **THEN** validation after lock admission rejects the candidate and leaves the saved document unchanged
