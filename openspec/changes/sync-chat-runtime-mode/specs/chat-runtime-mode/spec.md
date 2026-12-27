## ADDED Requirements

### Requirement: Chat runtime mode persists at creation

The Rust gateway SHALL persist a supported chat runtime mode atomically with the new session.

#### Scenario: The web client creates a Full access chat

- **WHEN** an authenticated user creates a chat with `chat.runtimeMode` set to `full-access`
- **THEN** the session state records that preference for the first turn

### Requirement: Owner changes apply during an ordinary ACP turn

The Rust gateway SHALL apply supported runtime mode changes to active ordinary ACP chats and their active project tool grants after the preference is saved.

#### Scenario: The owner chooses Full access from a pending approval

- **WHEN** the owner uses bulk approval with `switchToFullAccess` while an ordinary ACP chat is waiting for approval
- **THEN** the gateway saves and applies Full access before settling the pending requests
- **AND** subsequent ACP provider permission requests in the same turn use Full access

#### Scenario: The owner downgrades a Muse process with host access

- **WHEN** the owner switches a Muse chat launched with host access to Supervised
- **THEN** the gateway stops that process so a later turn can start with the supervised sandbox
