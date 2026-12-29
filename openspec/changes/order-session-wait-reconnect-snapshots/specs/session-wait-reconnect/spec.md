## ADDED Requirements

### Requirement: Reconcile current session waits when a socket reconnects

The Rust WebSocket gateway SHALL publish the original authenticated socket's current authorized session-wait snapshot in order with live wait updates.

#### Scenario: An existing wait clears during subscription

- **WHEN** a question or approval is resolved while the reconnecting socket checks session authority for its wait snapshot
- **THEN** the wait snapshot and live updates leave the resolved wait cleared

#### Scenario: Another chat begins waiting during subscription

- **WHEN** a chat begins waiting while snapshot preparation is in progress
- **THEN** the gateway checks authority for that chat before including its current wait
- **AND** the snapshot and live updates preserve that wait for an authorized original connection

#### Scenario: Subscription authority changes before publication

- **WHEN** the original socket or its credentials are replaced or the caller lacks access to a session
- **THEN** the gateway publishes wait details only within the original socket's current authority

#### Scenario: Snapshot preparation cannot finish

- **WHEN** the wait registry becomes unavailable or snapshot preparation exceeds its deadline
- **THEN** the gateway abandons that snapshot and keeps live wait processing available
