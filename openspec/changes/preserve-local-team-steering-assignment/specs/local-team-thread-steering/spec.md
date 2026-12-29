## ADDED Requirements

### Requirement: Preserve a local team assignment through an authorized direct steer

When an authorized owner directly steers a running local team Thread, the Rust gateway SHALL carry the current delivery into the replacement turn. The gateway SHALL check the current assignment, session, authority and cancellation before applying the correction. It SHALL make the applied state visible in the authorized team room while keeping the correction in its Thread.

#### Scenario: An owner directly steers a running local team delivery

- **GIVEN** a local Thread is executing a running delivery bound to the owner's room assignment
- **WHEN** the owner steers the Thread and the gateway starts the replacement turn
- **THEN** the replacement continues the same assignment and its outcome settles that delivery once
- **AND** the authorized room records one passive applied notice linked to the assignment
- **AND** the notice creates no dispatch and contains no steering text or private evidence
- **AND** independent Threads remain eligible under their existing rules

#### Scenario: A stop or a changed assignment supersedes the steer

- **WHEN** the owner stops work or its assignment, session or authority changes before the replacement is admitted
- **THEN** the gateway does not start the replacement or record an applied notice
- **AND** the delayed prior turn cannot advance or reopen the assignment

#### Scenario: The steer cannot start a replacement

- **WHEN** the requester lacks control, the active turn has already finished, or preparation of the replacement fails
- **THEN** the gateway records no applied notice and does not settle a second result
- **AND** a failed replacement after draining the old turn leaves no stranded delivery claim

#### Scenario: The owner steers a standalone local Thread

- **WHEN** the local Thread has no active team delivery
- **THEN** the existing steering route applies without adding an entry to room history
