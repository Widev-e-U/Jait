## ADDED Requirements

### Requirement: Propagate committed read receipts across devices

The Rust gateway SHALL schedule the existing owner-scoped dismissal once per successful unread-to-read transition through WebSocket or mobile notification reads, even if the request handler stops awaiting the result. It SHALL preserve the current chat ownership, device, session and exact receipt checks. Dismissal MUST NOT decide the underlying request.

#### Scenario: An owner disconnects after a chat read starts

- **WHEN** an authorized device marks the current chat notification read and the write commits while its handler is suspended or disconnected
- **THEN** offer the exact dismissal to the owner's eligible connected clients and configured phone delivery without requiring that handler to resume
- **AND** keep the read state for reconnect

#### Scenario: A user delivery is read from another device

- **WHEN** a socket or mobile request marks an owned user delivery read and the write succeeds
- **THEN** publish its existing empty-session dismissal even if the caller goes away
- **AND** exclude the original payload and leave pending decisions unchanged

#### Scenario: A read never changes the receipt

- **WHEN** a queued read is cancelled before dispatch, a write fails, or the identity is stale, foreign or already read
- **THEN** send no dismissal and preserve stored state and current access-denial behavior

#### Scenario: An interactive Chat approval settles across client apps

- **GIVEN** a web tab and Desktop are connected as the same owner
- **WHEN** a supervised interactive Chat requests an approval and its owner answers it
- **THEN** both clients receive the same keyed attention item and its dismissal
- **AND** Desktop receives native notification priority, the owner can reconnect to the saved receipt and another user sees none of it

#### Scenario: A Thread question settles across client apps

- **GIVEN** a web tab and Desktop are connected as the same owner
- **WHEN** an authorized Thread asks a question and the owner answers it
- **THEN** both clients receive the same keyed question and clear it after it settles
- **AND** only the owner receives its attention frames
