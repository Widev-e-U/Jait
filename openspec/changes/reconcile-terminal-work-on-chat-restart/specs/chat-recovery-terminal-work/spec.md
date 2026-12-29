## ADDED Requirements

### Requirement: Reconcile terminal work before resuming an interrupted chat

The Rust gateway SHALL check durable evidence for native terminal commands dispatched by the interrupted turn before automatically resuming that chat. It SHALL use only gateway-recorded identity and results authorized for the current owner and active session. It SHALL NOT dispatch a replacement command during reconciliation.

#### Scenario: An owner-scoped command has settled

- **GIVEN** the interrupted turn contains a tracked terminal command with a saved settlement for the same owner, session, terminal and execution
- **WHEN** the gateway checks the restart candidate
- **THEN** the resumed turn receives the verified settlement status and reference in the owning conversation
- **AND** reconciliation leaves command execution and terminal output access on their existing authorized paths

#### Scenario: A command outcome is unknown

- **GIVEN** the interrupted turn records a command start with no conclusive result or the recorded execution has no eligible settlement
- **WHEN** the gateway checks the restart candidate
- **THEN** the affected automatic continuation stays blocked with an owner-visible reason
- **AND** repeating the check does not dispatch the provider, consume an attempt or duplicate the reason
- **AND** independent chat sessions can proceed

#### Scenario: A saved result belongs to another owner, session or action

- **WHEN** a result exists without a trusted identity match to the interrupted command and its owning active conversation
- **THEN** the gateway does not disclose or reuse the result
- **AND** the affected automatic continuation stays blocked if its outcome is still unknown

#### Scenario: A newer stop withdraws the restart candidate

- **WHEN** the owner has stopped the interrupted chat before its automatic recovery can proceed
- **THEN** the stale candidate cannot start a provider turn even if a matching settlement exists

#### Scenario: The interrupted turn has no applicable terminal work

- **WHEN** an otherwise eligible interrupted chat has no native terminal command that needs reconciliation
- **THEN** it remains on the existing restart path
