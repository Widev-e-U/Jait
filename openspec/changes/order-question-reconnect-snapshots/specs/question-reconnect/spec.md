## ADDED Requirements

### Requirement: Reconcile pending questions at reconnect

The Rust WebSocket gateway SHALL publish an authenticated client's pending question snapshot in order with live question events, using current pending identities and existing owner and session delivery checks.

#### Scenario: An answer arrives during subscription

- **WHEN** an authorized device answers a question while another device is checking session authority for its pending snapshot
- **THEN** the reconnecting device does not restore the answered question to its pending list
- **AND** the original answer is accepted at most once

#### Scenario: A newly raised question reaches the device during subscription

- **WHEN** a new pending question is raised during snapshot preparation
- **THEN** the snapshot and live events leave that question visible once if the original socket is still authorized
- **AND** the gateway checks any newly encountered session before including its question

#### Scenario: Subscription authority changes before publication

- **WHEN** the original socket is replaced, its credentials change or the caller lacks access to a question's session
- **THEN** the gateway does not disclose pending question identities outside the original socket's current authorization
