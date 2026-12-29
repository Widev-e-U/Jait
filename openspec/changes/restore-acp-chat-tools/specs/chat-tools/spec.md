## ADDED Requirements

### Requirement: Ordinary chats share their authorized tools

The gateway SHALL provide the same enabled email, plan, thread, meeting note and agent profile tools to ordinary local chats with a live ACP grant as to native interactive chats, whether or not a project is selected.

#### Scenario: An owner asks a personal or project chat about email

- **WHEN** an ordinary local provider turn discovers and calls enabled email tools
- **THEN** the gateway exposes them in direct and scripted discovery and executes them with the chat owner's mailbox scope and the usual action review

#### Scenario: A tool is disabled or the caller lacks authority

- **WHEN** a caller lacks an eligible grant or the user disables a tool
- **THEN** the new provider path neither advertises nor executes the tool for that caller and existing separately scoped access remains unchanged

#### Scenario: An owner disables a file permission

- **WHEN** an owner disables file reads or writes during a chat
- **THEN** the next tool listing and search omit the attachment actions that require that permission and keep unrelated email tools available

#### Scenario: A paired device requests mailbox access

- **WHEN** a caller uses a paired project grant
- **THEN** only the existing project attachment upload may be offered among the personal tools, subject to file access, the grant and individual review
