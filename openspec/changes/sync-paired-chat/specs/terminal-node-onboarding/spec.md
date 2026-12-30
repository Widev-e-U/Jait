## ADDED Requirements

### Requirement: Paired web chat access

The web app SHALL use supervised execution when the selected project is a paired terminal, without changing unrelated access preferences.

#### Scenario: Continue a terminal chat with an older web setting
- **WHEN** a web client opens a paired chat with Full Access saved or creates one with Full Access as the account default
- **THEN** the composer shows supervised access and the web send uses the paired device under supervision

#### Scenario: Show a connected paired terminal
- **WHEN** a connected terminal is absent from the desktop device list
- **THEN** the project and provider selector use the authenticated terminal connection to determine whether the device is online

#### Scenario: Reject unsupported actions
- **WHEN** a client explicitly requests Full Access, Swarm or an unsupported provider on a paired node
- **THEN** the gateway rejects the request before execution and the web client explains the supported options

#### Scenario: Keep ordinary chats independent
- **WHEN** the owner uses an unrelated local or personal chat
- **THEN** its selected access mode remains available

### Requirement: Live paired chat selection

The terminal and web clients SHALL share the same session's provider, model, reasoning effort and supported chat mode without requiring a message or reload.

#### Scenario: Change selection from terminal
- **WHEN** a user starts a paired chat with a remembered selection or uses the terminal picker, commands or shortcuts
- **THEN** the open browser and a later reload show the saved selection and other providers' model choices are retained

#### Scenario: Change selection from web
- **WHEN** a web user changes or clears the selection in the active terminal chat
- **THEN** an idle terminal updates its status and uses that selection on the next turn without losing the draft

#### Scenario: Switch or reconnect
- **WHEN** a client resumes a chat, receives a late update for a prior chat, or reconnects after interruption
- **THEN** it uses the active chat's saved selection and ignores stale updates

#### Scenario: Reject unrelated reads and writes
- **WHEN** the credentials, owner, device, session or project binding are not valid
- **THEN** the scoped API denies access without exposing other state or executing locally
