## ADDED Requirements

### Requirement: Browse the trusted folder from web chat
The gateway SHALL let the owner of an active terminal project browse the same trusted folder in the web client, using only the paired device for remote file access.

#### Scenario: Select a terminal chat or a new chat in the same project
- **WHEN** the owner selects either chat with the paired node online and the folder still trusted
- **THEN** the gateway checks the exact folder on the paired node and opens a session-owned remote surface with the requested panel visibility
- **AND** the web client can list folders, inspect metadata and read text on that device

#### Scenario: Access changes or the target does not match
- **WHEN** the owner, session, project, node, path or live grant does not match or the device disconnects
- **THEN** the request fails without consulting gateway files or a different device
- **AND** a replaced surface cannot be used to read files

#### Scenario: Switch chats in one paired project
- **WHEN** the owner switches to another chat or a draft under the same root
- **THEN** the browser drops the old device connection and waits for the destination chat's own file connection before reading the panel
- **AND** an interrupted folder listing can be retried on that device without opening a different project

#### Scenario: Folder is unavailable when chat opens
- **WHEN** the device or its folder cannot be reached from the file panel
- **THEN** the selected chat stays accessible and the client avoids duplicate generic alerts and unscoped file retries

#### Scenario: Unsupported remote operation
- **WHEN** a caller requests mutation, binary preview, download or another unsupported operation on a remote surface
- **THEN** the gateway refuses it without bypassing the existing approval process

#### Scenario: Open a local project
- **WHEN** a user opens a gateway project
- **THEN** its existing local file operations and panel preferences continue to work
