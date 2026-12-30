## ADDED Requirements

### Requirement: Declared built-in tool consent

The gateway SHALL use a registered built-in tool's explicitly declared consent level and risk when no gateway profile rule applies. Session scope and action-specific approval rules SHALL still apply.

#### Scenario: An authorized worker searches saved memory

- **WHEN** a supervised thread is permitted to use the built-in saved-memory search
- **THEN** the gateway runs the search without requiring a chat approval

#### Scenario: An explicit gateway policy applies

- **WHEN** a gateway policy specifies consent for a tool with a declared default
- **THEN** the gateway applies the explicit policy

#### Scenario: A tool has no trusted consent declaration

- **WHEN** a tool has neither a gateway policy nor a consent declaration from a registered built-in
- **THEN** the gateway applies the unclassified-tool policy
