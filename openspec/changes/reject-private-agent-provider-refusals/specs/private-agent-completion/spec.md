## ADDED Requirements

### Requirement: Preserve private agent checkpoints on provider refusal

The private agent runner SHALL treat a Chat Completions message with a nonempty refusal string as a failed completion.

#### Scenario: An explicit refusal accompanies valid result JSON

- **GIVEN** a private agent has a saved result and checkpoint
- **WHEN** a provider reply includes a nonempty refusal and valid result JSON with an ordinary stop
- **THEN** the work follows the existing retry path and its saved result and checkpoint are preserved

#### Scenario: A completion has no explicit refusal

- **WHEN** a successful provider reply has a missing, null, or empty refusal
- **THEN** the private completion can return the reply text under the existing checks
