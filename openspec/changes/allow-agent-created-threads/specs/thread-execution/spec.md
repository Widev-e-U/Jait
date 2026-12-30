## ADDED Requirements

### Requirement: Saved agents can create work threads

The gateway SHALL allow a saved agent with access to thread control to create and start new threads for authorized work.

#### Scenario: Start a thread for authorized work

- **WHEN** a saved agent requests a new thread with a valid prompt and execution settings
- **THEN** the gateway creates the thread and starts it if requested

#### Scenario: Create several threads

- **WHEN** a saved agent passes valid thread definitions to `create_many`
- **THEN** the gateway accepts the request and applies the usual creation and start behavior

#### Scenario: Preserve the caller's authority

- **WHEN** a saved agent creates a thread from a restricted execution context
- **THEN** the gateway binds the new thread to the same saved profile and authorized project
- **AND** the new thread retains the caller's tool restrictions and consent requirements

#### Scenario: An authorized scheduled project check

- **WHEN** a scheduled project check has full-access authority and may use thread control
- **THEN** it can request a new thread with immediate start within that authority
- **AND** the child retains the scheduled check's recorded consent source and tool restrictions

#### Scenario: An active scheduled check loses permission to create work

- **WHEN** the current recorded scope of a scheduled check excludes thread control
- **THEN** the gateway rejects immediate child creation even if the tool was available at the start of the turn
- **AND** the request creates no child and starts no execution

#### Scenario: Halted execution

- **WHEN** the user's agents are halted
- **THEN** the gateway rejects a request to create or start a thread
