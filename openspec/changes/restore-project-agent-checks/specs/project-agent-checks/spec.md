## ADDED Requirements

### Requirement: Busy status reflects live work
The scheduler SHALL ignore historical blocked deliveries for ended threads while respecting active work, recovery, cooldowns, pauses and owner stops.

#### Scenario: An assignment ended
- **WHEN** a completed, failed or interrupted thread has a blocked delivery
- **THEN** the delivery alone does not suppress a scheduled or manual decision

#### Scenario: Work remains in flight
- **WHEN** a running or blocked thread, queued or running delivery, active chat or recovery exists for that agent
- **THEN** the scheduler defers the check

### Requirement: Project checks use current authority
The runner SHALL consider owned open milestones and adaptive rules in an active project team and use only a verified local project and the configured provider within supervised permissions.

#### Scenario: A worker has a concrete next step
- **WHEN** the decision selects work on an active assigned milestone in the agent's project
- **THEN** the worker may start in the verified workspace on its assigned provider with its saved tool limits

#### Scenario: An agent has adaptive instructions only
- **WHEN** an active project member has a due authorized source review and no personal milestone
- **THEN** the review conveys no assignment or permission to resume interrupted work

#### Scenario: Evidence or permissions change
- **WHEN** the profile, goal, ownership, activity, workspace or tool scope changes before admission
- **THEN** the pending project run is refused

#### Scenario: The run is private or restricted
- **WHEN** private work or a restricted tool list cannot be enforced on the chosen provider
- **THEN** no external provider is started

### Requirement: Follow-ups preserve authority
The gateway SHALL preserve existing permissions on newly created goal follow-ups and avoid duplicate grants.

#### Scenario: A coordinator continues an active goal
- **WHEN** a follow-up is queued and then claimed for the same goal
- **THEN** it retains its source consent session and limits and a retry does not broaden them

### Requirement: Target project changes and follow-ups

The gateway SHALL combine relevant project changes and timed rechecks for an active goal into at most one pending review per owner, agent and room. A review SHALL use the current authorized context, preserve user stops and leave ordinary project and private provider restrictions intact.

#### Scenario: An assignment changes
- **WHEN** ownership or status of an open milestone changes
- **THEN** the eligible owner can assess it before the next periodic sweep, and repeated unchanged writes create no additional checks

#### Scenario: Ownership changes while a review is pending
- **WHEN** a member loses their last actionable milestone on the current goal
- **THEN** retire their obsolete review in the room transaction, retain reviews for members who still have work and queue an eligible new owner once

#### Scenario: A worker finishes while a coordinator waits
- **WHEN** an in-scope assignment ends and ordinary coordination has not already queued a response
- **THEN** the coordinator can assess the current outcome without receiving private content or restarting the worker

#### Scenario: A worker is stopped
- **WHEN** the owner or a tool stops a delegated thread
- **THEN** the stop stays passive and a review does not restart the stopped work

#### Scenario: A saved agent needs more time
- **WHEN** a project decision requests a later review
- **THEN** retain a bounded due time across restart, create no execution now and combine any intervening relevant event with the delayed review

#### Scenario: A competing event arrives
- **WHEN** an agent is busy, the decision service fails or evidence changes during a decision
- **THEN** preserve newer work, defer safely and prevent a duplicate or unauthorized execution
