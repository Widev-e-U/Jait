## ADDED Requirements

### Requirement: Preserve owner control of pending manual approval

The gateway SHALL reject a different authenticated account attempting to approve a pending manual addition even when that account knows the request ID.

#### Scenario: Another account submits the owner's request ID

- **WHEN** another signed-in account submits one-time approval for the pending manual request
- **THEN** the gateway returns 404 and the same request remains pending for the owner without file changes or discovery
- **AND** the owner can still approve once and the disabled writer leaves storage and the listener untouched

#### Scenario: The owner repeats a one-time decision

- **WHEN** the owner approves the same resolved request again with scope once
- **THEN** the gateway returns 404, the pending list stays empty and no manual is written or discovered
