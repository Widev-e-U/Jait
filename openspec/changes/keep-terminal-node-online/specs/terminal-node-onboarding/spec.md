## ADDED Requirements

### Requirement: Remember the node lifetime
The CLI SHALL offer single-session and background use for an interactive paired node, remember the choice for that gateway and device, and let the user change it later in CLI settings.

#### Scenario: Choose single-session use
- **WHEN** a user selects a single session and quits terminal chat
- **THEN** the connection closes and subsequent chats reuse the choice without enabling a service

#### Scenario: Keep a node online
- **WHEN** a user selects background use and closes the terminal
- **THEN** the paired node continues to serve the gateway, reconnects after interruption, and a later terminal chat reuses the device connection

#### Scenario: Switch back to single-session use
- **WHEN** the user changes CLI settings to single-session use
- **THEN** background operation and automatic startup stop and the pairing and folder trust choices are retained

#### Scenario: Decline or cancel
- **WHEN** the user cancels initial setup or denies folder trust
- **THEN** the CLI does not enable a new background service or share the folder

### Requirement: Preserve folder trust across terminal lifetimes
Background operation SHALL keep only matching, remembered folders available to scoped project tools after the terminal closes.

#### Scenario: Grant access once
- **WHEN** the user trusts a folder for one session and that terminal goes away
- **THEN** the node drops the temporary folder grant even if chat did not exit cleanly

#### Scenario: Change a folder grant
- **WHEN** the user removes remembered trust
- **THEN** the folder is no longer available to scoped tools after its active chat closes

### Requirement: Use a paired project from web chat
The gateway SHALL route an authenticated owner's supported web chats in a matching remote project through the supervised paired node tools.

#### Scenario: Open a project from the web
- **WHEN** the owner sends a web chat message in the terminal project with the node connected
- **THEN** the gateway uses that project's exact node and root for approved tool calls, including a new chat started in the project

#### Scenario: Review paired operations
- **WHEN** a gateway tool explicitly targets a paired device or a project chat requests a file change or command on the device
- **THEN** the gateway requires a decision for that operation and checks the live device and grants before dispatch

#### Scenario: Reject unavailable or mismatched projects
- **WHEN** the node is offline, its credential has been revoked, or the project, owner or root does not match
- **THEN** the gateway refuses the operation without running on the gateway filesystem or another node
