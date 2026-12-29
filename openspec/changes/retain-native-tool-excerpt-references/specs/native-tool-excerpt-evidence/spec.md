## ADDED Requirements

### Requirement: Preserve a trace reference when native request budgeting shortens a tool result

When fitting a native model request, the Rust gateway SHALL include a bounded reference to the exact persisted tool attempt in a shortened result when its source identity is known and the reference fits. A lookup SHALL enforce the current chat, owner and tool access boundaries. Original records SHALL remain under their existing retention and access rules.

#### Scenario: An older log is reduced to an excerpt

- **GIVEN** a retained native tool attempt has a result larger than the available model budget
- **WHEN** the coordinator or provider includes only an excerpt
- **THEN** the excerpt carries the arguments for the exact saved chat, source message and tool call
- **AND** an authorized lookup resolves that attempt without dispatching the tool again

#### Scenario: The exact result is outside the current access scope

- **WHEN** another owner or a worker outside the chat's granted scope uses the excerpt's reference
- **THEN** the trace denies access and discloses no tool data

#### Scenario: The source is unknown or the reference cannot fit

- **WHEN** no authorized source identity is associated with a result or the complete reference cannot fit the remaining budget
- **THEN** the gateway uses its ordinary shortening notice and does not invent an exact reference
- **AND** normal request capacity checks still apply
