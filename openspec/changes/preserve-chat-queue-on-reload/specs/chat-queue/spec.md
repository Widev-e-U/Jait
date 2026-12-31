## ADDED Requirements
### Requirement: Safe queue restoration
The web client SHALL restore the active chat queue without writing an empty initialization back and retain unacknowledged additions.

#### Scenario: Missing queue on startup
- **WHEN** a full snapshot omits the queue
- **THEN** the browser sends no deletion

#### Scenario: Early addition
- **WHEN** a user queues a message before the first snapshot
- **THEN** the saved and new messages are preserved once each

#### Scenario: Explicit removal
- **WHEN** the user removes the final item
- **THEN** the empty queue is persisted
