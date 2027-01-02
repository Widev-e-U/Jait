## ADDED Requirements

### Requirement: Reconcile running chat indicators

The web client SHALL reconcile confirmed running indicators with the gateway after missed stream changes, including while the connection remains open.

#### Scenario: The open chat finishes without a sidebar stop

- **WHEN** the transcript finishes and the gateway no longer lists the chat as streaming
- **THEN** its row stops spinning and the project running count decreases without a reload
- **AND** other running chats retain their indicators

#### Scenario: A background chat finishes silently

- **WHEN** a background chat misses its stop event and the visible sidebar still counts it
- **THEN** the client rechecks the gateway and removes the stale indicator

#### Scenario: A follow-up starts or a check fails

- **WHEN** a check still lists a running chat, a send is pending, or the gateway does not respond
- **THEN** elapsed time or an idle composer alone does not clear the running indicator
- **AND** the client stops rechecking when there are no confirmed streams
