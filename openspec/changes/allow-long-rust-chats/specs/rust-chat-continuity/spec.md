## ADDED Requirements

### Requirement: A conversation can outgrow the former storage quotas
The gateway SHALL accept valid messages and stream frames regardless of cumulative event counts and bytes, and preserve the original journal.

#### Scenario: An existing chat has reached the stream cutoff
- **WHEN** an authorized user continues the chat past the former stream count or byte limit
- **THEN** the gateway records the request, reply frames and final state and can read them after rebuilding the transcript

#### Scenario: Saved messages exceed the former history limits
- **WHEN** a chat has more than 16,384 model events or more than 64 MiB of saved history
- **THEN** the user can append a new turn and read both old and new messages in order

### Requirement: Working data stays bounded
The gateway SHALL preserve per-record validation, owner checks, recovery checks and provider request limits.

#### Scenario: The saved journal exceeds the model budget
- **WHEN** a new turn needs a smaller model context
- **THEN** replay keeps recent complete exchanges and signals omitted history without deleting messages or allowing repeated tool calls

#### Scenario: Invalid writes and incomplete turns
- **WHEN** a caller lacks ownership, submits an oversized frame or starts a turn before the previous turn has settled
- **THEN** the gateway rejects that operation without changing the saved history
