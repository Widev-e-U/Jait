## ADDED Requirements

### Requirement: Rejoin an active chat

The chat SHALL display the partial answer when reopened and append events after the snapshot cursor in order.

#### Scenario: The saved stream includes provider diagnostics

- **WHEN** an owner reopens an active chat with reply text and a provider diagnostic already saved
- **THEN** the partial reply appears immediately and later text appends exactly once

### Requirement: Steering uploads

The gateway SHALL accept valid steering attachments within the normal chat upload budget.

#### Scenario: The image exceeds the transcript frame budget

- **WHEN** an owner steers with a screenshot that fits the upload budget but exceeds the transcript frame budget
- **THEN** the provider receives the original image and the chat shows its filename

### Requirement: ACP steering completes at an available boundary

The gateway SHALL preserve pending steering across a recoverable ACP session failure before steering delivery starts and use a follow-up when concurrent steering cannot complete.

#### Scenario: A reused session fails before consuming the steer

- **WHEN** an ACP turn retries in a fresh session before it has delivered any guidance
- **THEN** the fresh session receives the guidance queued for that turn

#### Scenario: The provider cancels a concurrent steer

- **WHEN** the provider cancels the concurrent request while the chat turn remains active and the owner has kept the steer queued
- **THEN** the gateway delivers the steer through the follow-up path with a single receipt in the transcript
