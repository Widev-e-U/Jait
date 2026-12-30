## ADDED Requirements

### Requirement: Isolate consent on identical manual retries

The Rust gateway SHALL require a fresh individual decision for an identical staged manual retry after an approved attempt is cancelled while waiting for the document lock.

#### Scenario: An owner repeats a cancelled request

- **WHEN** the same owner retries the same manual in the same chat with the same action identifier
- **THEN** the new request has a distinct identifier and replaying the old approval leaves it pending
- **AND** only a fresh approval admits the retry and cancellation after admission leaves the stored bytes unchanged
