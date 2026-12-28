## ADDED Requirements

### Requirement: Bounded terminal completion prompts

The Rust gateway SHALL bound the command and output included in model-facing background terminal completion notifications and preserve the exit status and execution references.

#### Scenario: Verbose command finishes during an active chat

- **WHEN** a background command finishes with output larger than the provider's input limit
- **THEN** the gateway delivers a bounded preview and execution references to the active chat
- **AND** the chat can complete without reopening the turn

#### Scenario: Verbose command finishes while the chat is idle

- **WHEN** a background command finishes while its chat is idle
- **THEN** the continuation uses a bounded preview with the exit status and execution references
