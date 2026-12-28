## ADDED Requirements
### Requirement: Separate project chat from a local provider
The gateway SHALL offer project.chat.create to an ordinary interactive personal ACP chat with project tools and require individual approval through the existing chat reviewer.

#### Scenario: Start a separate project conversation
- **WHEN** an eligible personal chat requests another project chat with a message
- **THEN** discovery exposes project.chat.create and approved submission uses the separate chat route without moving the caller

#### Scenario: Restricted caller
- **WHEN** a caller lacks an active personal project-tool grant
- **THEN** creation is unavailable for both discovery and execution

#### Scenario: Caller uses full access
- **WHEN** a caller with full access omits runtimeMode while creating a chat
- **THEN** the gateway SHALL review and start the new chat in supervised mode and leave the caller unchanged
