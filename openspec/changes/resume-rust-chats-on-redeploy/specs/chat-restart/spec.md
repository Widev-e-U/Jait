## ADDED Requirements

### Requirement: Rust gateway redeploy continues interrupted chats
The Rust gateway SHALL continue eligible owner-bound chat turns from durable history after process replacement.

#### Scenario: Graceful redeploy during a turn
- **WHEN** a gateway shutdown interrupts an active recoverable chat
- **THEN** the replacement gateway starts a continuation from saved context with the original owner and saved selection

#### Scenario: Completed or explicitly cancelled turn
- **WHEN** a turn finishes normally or is explicitly stopped before shutdown
- **THEN** the replacement gateway does not continue it

#### Scenario: Several interrupted chats
- **WHEN** four eligible chats await recovery and normal admission has capacity
- **THEN** the Rust gateway can dispatch all four without waiting for any of their provider responses to finish
