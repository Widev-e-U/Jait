## ADDED Requirements

### Requirement: Record a direct delegated Thread stop in the affected conversation

When the Rust gateway commits a direct owner stop that cancels delegated work, it SHALL record a passive notice in the authorized team room. It SHALL use only the room assignment and the fact of the stop and SHALL preserve the existing delivery and late-result guards.

#### Scenario: An owner directly stops delegated work

- **GIVEN** a Thread has running or queued deliveries with a valid assignment in its owning room
- **WHEN** the owner uses the authenticated Thread stop
- **THEN** the affected room records one gateway stop notice linked to the assignment and the deliveries become cancelled in the same commit
- **AND** the notice is available in authorized room history after reconnect and does not create another delivery
- **AND** the stop leaves other Threads eligible under their existing rules

#### Scenario: A stop is denied or refers to a different scope

- **WHEN** the requester cannot stop the Thread, the provider stop fails, or the Thread binding has changed
- **THEN** the request leaves the room history and delivery statuses unchanged
- **AND** an unrelated or foreign room never receives a notice

#### Scenario: A stop is repeated or a cancelled worker returns late

- **WHEN** the owner repeats the stop without new pending work or a cancelled delivery finishes late
- **THEN** there is no duplicate stop notice and the late result cannot advance the cancelled assignment

#### Scenario: The Thread has no applicable room assignment

- **WHEN** an otherwise authorized stop has no pending delivery with a valid room assignment
- **THEN** the existing stop response and Thread state still apply
