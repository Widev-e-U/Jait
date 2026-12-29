## ADDED Requirements

### Requirement: Bind HTTP question access to the intended user

The Rust gateway SHALL list, accept answers to and cancel a pending question through authenticated HTTP surfaces only for its recorded owner.

#### Scenario: An authenticated owner answers a pending question

- **WHEN** the recorded owner submits an answer to a pending question
- **THEN** the gateway delivers that answer to the waiting task once
- **AND** a later answer does not change the result or repeat its delivery

#### Scenario: The caller is outside the question's scope

- **WHEN** a caller lists questions, submits an answer or cancels a question that belongs to another user or lacks a recorded owner
- **THEN** the gateway returns no question content and leaves the pending question unchanged
- **AND** requesting a specific session does not expand the caller's access
