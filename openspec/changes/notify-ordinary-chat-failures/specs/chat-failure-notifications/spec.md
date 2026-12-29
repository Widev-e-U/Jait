## ADDED Requirements

### Requirement: Tell the owner when an ordinary chat fails

The Rust gateway SHALL deliver the existing generic failure notification for an ordinary failed chat turn through the owner's configured chat notification channels. It SHALL preserve the chat read state contract and keep error details private.

#### Scenario: An ordinary provider turn fails

- **WHEN** a chat turn ends with a persisted provider error outside team or goal work
- **THEN** the owner receives a completion notification with error severity, toast enabled, title "Chat failed", body "Open the chat to review the error." and a link to the affected chat
- **AND** the alert contains no private diagnostic or prompt content and requires no model summary
- **AND** reconnect and read updates use the existing chat replacement identity

#### Scenario: Another path owns the outcome

- **WHEN** a goal turn or team assignment fails, the user cancels, shutdown interrupts the turn, or the round limit offers continuation
- **THEN** no ordinary failure alert is recorded
- **AND** the existing continuation, recovery or goal attention behavior is preserved

#### Scenario: Delivery loses authority

- **WHEN** the chat is deleted, ownership changes, or the turn no longer qualifies before notification storage
- **THEN** suppress the alert without replacing existing read state
- **AND** no foreign socket or push recipient receives it


#### Scenario: A failure cannot be classified safely

- **WHEN** the turn is a background command continuation, stream persistence fails, or the gateway cannot determine goal or team ownership
- **THEN** leave the existing notification and its read state unchanged

#### Scenario: An inactive goal is unchanged

- **WHEN** an ordinary chat fails with a previously inactive goal that still has the same identity and revision
- **THEN** the owner can receive the generic failure alert even when follow-up messages remain queued

#### Scenario: Another turn starts before the failed turn records its alert

- **WHEN** a later turn is started, interrupted or finished before the failure notification is stored
- **THEN** suppress the older failure without overwriting the current notification or read state
- **AND** keep ordinary queued work distinct from a later admitted turn

#### Scenario: The original project or turn can no longer be confirmed

- **WHEN** the project binding changes, the failed turn is missing or the saved terminal event cannot be confirmed
- **THEN** leave the existing receipt unchanged and publish no failure alert

#### Scenario: An error is persisted before its request frame

- **WHEN** the owner's latest failed turn has the terminal log as its lifecycle anchor and no later turn has begun
- **THEN** allow the ordinary generic failure notification under the existing goal, ownership and team rules
