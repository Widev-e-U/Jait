## ADDED Requirements

### Requirement: Restart local provider state after an accepted prompt edit

When an edit commits, the gateway SHALL retire the local ACP session for the edited chat before admitting another provider turn. The first subsequent provider prompt SHALL use the corrected durable history. Ordinary provider reuse and existing authorization checks SHALL continue to apply.

#### Scenario: An accepted edit replaces the history in a warm local provider

- **GIVEN** a local ACP session already received the earlier dialogue and the turn selected for replacement
- **WHEN** the owner accepts the edit and sends a corrected prompt
- **THEN** the gateway uses a fresh ACP session for that chat
- **AND** its first prompt contains the retained dialogue and the correction while excluding the superseded prompt and answer

#### Scenario: A stale or unsuccessful edit leaves a warm session eligible for reuse

- **WHEN** the request fails ownership or message checks or the transaction rolls back
- **THEN** the edit leaves the idle provider session and durable history eligible for normal reuse

#### Scenario: Another send races the edit

- **WHEN** a queued or direct send arrives while the gateway settles the edit
- **THEN** the new turn starts only after the accepted cut and provider retirement finish, or receives the existing busy response
- **AND** a committed edit still retires the prior session when the response connection closes during settlement

#### Scenario: Two chats use the same local provider

- **WHEN** an accepted edit changes one chat while another has a warm session
- **THEN** the gateway retires the edited chat's session and leaves the other eligible for reuse
- **AND** routine follow-up in the corrected chat can reuse its replacement session
