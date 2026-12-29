## ADDED Requirements

### Requirement: Stalled ACP chat writer

The gateway SHALL consume ACP updates independently of chat persistence within bounded per-turn memory, disk and no-progress limits.

#### Scenario: The writer stalls past the old owner deadline

- **WHEN** a single prompt emits 66 numbered updates while the first write takes 22.776 seconds
- **THEN** all 66 updates commit once in order before successful completion
- **AND** a slow live subscriber can replay the committed sequence

#### Scenario: A burst exhausts memory

- **WHEN** pending updates exceed the in-memory budget and fit the spill budget
- **THEN** private spill storage preserves text, tool and control boundaries in order and is released on exit

#### Scenario: Control during a delayed write

- **WHEN** the writer is blocked and cancellation or an approval decision arrives
- **THEN** the gateway handles control independently, preserves consent restrictions and cannot expose unwritten text as a completed answer

#### Scenario: Sustained overload

- **WHEN** no write progresses before the deadline or pending storage is exhausted
- **THEN** delivery fails locally with a specific diagnostic, retains committed events and never resends the prompt or runs tools again
- **AND** slow writes and queue pressure are diagnosable without logging event contents

#### Scenario: An interrupted write has staged text

- **WHEN** a single update or batch fails or is cancelled before the writer acknowledges it
- **THEN** the partial reply in history contains only the acknowledged text and thinking from that attempt

#### Scenario: Approval ordering after a session mode change

- **WHEN** the owner switches a running ACP session to supervised mode before the next permission request
- **THEN** the gateway records the approval activity before asking the owner and rejects approvals from other users
- **AND** stopping the turn prevents a late decision from reaching the provider
