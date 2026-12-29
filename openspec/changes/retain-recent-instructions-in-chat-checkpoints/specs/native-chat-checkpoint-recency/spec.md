## ADDED Requirements

### Requirement: Preserve the most recent prior user instruction in native chat checkpoints

When creating a durable native chat checkpoint, the Rust gateway SHALL keep the most recent preceding source-backed user turn in the retained history. It SHALL preserve the turn's original role and ordering and apply the existing owner and model-capacity boundaries.

#### Scenario: An older prefix is compacted after a user correction

- **GIVEN** earlier turns can be compacted and the immediately preceding user turn contains a correction
- **WHEN** the native model generates a checkpoint for the next request
- **THEN** the preceding user turn comes from the original history in the new request and when the authorized chat is resumed
- **AND** the current prompt follows it, even if the summary omits the correction or the gateway uses a degraded summary

#### Scenario: The recent history does not leave room for a checkpoint

- **WHEN** the newest prior turn is the only preceding turn or keeping it makes the checkpoint exceed the selected model's capacity
- **THEN** the gateway does not persist a checkpoint that excludes that turn
- **AND** live request admission continues to enforce its existing limits

#### Scenario: Another owner attempts to load the retained instruction

- **WHEN** an account without access to the conversation tries to recover the checkpoint or its source prompt
- **THEN** the gateway does not disclose either
