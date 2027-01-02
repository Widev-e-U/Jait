## ADDED Requirements

### Requirement: Apply redactions during pending Messenger sends

The Rust gateway SHALL allow sync to record redactions during an outstanding text send or edit response, without allowing other owner commands to overtake it or concurrent access to device keys.

#### Scenario: An event is removed before the server replies

- **GIVEN** a pending send or edit and a joined room
- **WHEN** a sync removes the pending event or its original
- **THEN** the gateway records the redaction before the send is acknowledged
- **AND** the acknowledgement cannot restore the removed content to the room cache
- **AND** an ordinary confirmed edit to a current message still works

#### Scenario: The connection or room changes

- **WHEN** a send finishes after the session is replaced or room access is lost
- **THEN** no message is added to the changed session or unavailable room
- **AND** the caller receives the server's original success result for a delivered send

#### Scenario: Another command waits

- **WHEN** another command queues while a send is waiting for its reply
- **THEN** it cannot overtake the send
- **AND** cancellation releases the turn without blocking the next operation
