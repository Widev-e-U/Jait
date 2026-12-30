## ADDED Requirements

### Requirement: Keep temporary conversation contents within the active session

The Rust gateway SHALL keep temporary Chat conversation state outside durable history, replay, recovery and tool evidence storage. Only an authorized caller within the live session SHALL be able to access that state. Ending the session or restarting the gateway SHALL make that state unavailable.

#### Scenario: An owner opens and resumes a live temporary Chat

- **GIVEN** the authenticated owner explicitly chooses temporary context
- **WHEN** the owner sends a message and reconnects before ending the session
- **THEN** the gateway serves the live conversation to the owner
- **AND** rejects an unrelated Chat, saved agent or foreign account that tries to retrieve it

#### Scenario: A turn ends while an operation is pending

- **GIVEN** a temporary Chat has queued input or an admitted tool operation
- **WHEN** the owner ends the session
- **THEN** close the session and discard its conversation state
- **AND** keep subsequent or late results from restoring temporary contents

#### Scenario: The gateway restarts

- **GIVEN** a temporary Chat accepted a message and produced a streamed response or tool result
- **WHEN** the gateway restarts after the session ends or while it is active
- **THEN** the conversation, any summaries and any tool evidence cannot be recovered through history, replay, export or memory
- **AND** no automatic recovery resumes the temporary turn

### Requirement: Enforce temporary context limits and read-only memory

The Rust gateway SHALL default to read-only access to the relevant authorized memories for a temporary Chat. It SHALL apply explicit context limits to both model inputs and tool reads. It SHALL refuse to save or mutate memory from the temporary Chat and preserve all current authorization and consent checks.

#### Scenario: The user asks for an authorized preference

- **WHEN** a temporary turn asks to use an authorized existing preference
- **THEN** the eligible preference can inform that answer
- **AND** the conversation cannot create or change a saved memory

#### Scenario: The user restricts the answer to supplied material

- **WHEN** the user's temporary turn explicitly limits context to the supplied document
- **THEN** exclude earlier conversations and saved personal context from that request and its tool lookups
- **AND** retain the supplied material in the live turn

#### Scenario: The owner permits only one type of saved context

- **WHEN** a temporary turn limits retrieval to the saved language preference
- **THEN** supply only eligible evidence for that preference
- **AND** apply the same restriction after a provider change

#### Scenario: An expired memory is found during lookup

- **GIVEN** a temporary turn can read authorized memories with an expired entry in storage
- **WHEN** the turn searches for that entry
- **THEN** omit it without deleting or updating the saved row

#### Scenario: A transport cannot enforce temporary retention

- **GIVEN** the owner chooses a provider or execution transport that can save or expose temporary contents outside the live gateway session
- **WHEN** the user sends a temporary turn
- **THEN** reject the selection before delivering the conversation
- **AND** keep native backends with the live-only gateway contract available

### Requirement: Describe the local retention policy

The gateway SHALL make the effective temporary retention and memory policies available to the owner. It SHALL distinguish gateway handling from any applicable provider retention.

#### Scenario: The owner selects temporary context

- **WHEN** the owner selects or inspects a temporary Chat
- **THEN** disclose the effective local lifetime and memory policy
- **AND** present applicable provider retention separately
