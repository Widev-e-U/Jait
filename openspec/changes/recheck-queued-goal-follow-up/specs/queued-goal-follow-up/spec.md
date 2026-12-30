## ADDED Requirements

### Requirement: Recheck automatic team goal follow-ups before start

The Rust gateway SHALL verify that a queued automatic coordinator follow-up still reflects the active goal, current milestone status and owners and currently eligible workers at claim and admission. It SHALL retain the existing owner, project and handoff authority checks.

#### Scenario: An existing follow-up remains current

- **WHEN** a queued follow-up still describes current milestone progress and each referenced worker remains eligible
- **THEN** the gateway may admit the current coordinator under its recorded authority
- **AND** the same check applies to a follow-up queued before this gateway update

#### Scenario: A milestone changes within the same goal revision

- **WHEN** a queued or claimed follow-up refers to progress that has since changed or an owner of a referenced milestone is reassigned
- **THEN** the gateway does not start the outdated coordinator prompt
- **AND** the room remains eligible to deliver unrelated authorized work

#### Scenario: A selected worker becomes ineligible

- **WHEN** a worker named by an automatic follow-up is paused or leaves the team before admission
- **THEN** the gateway does not start the outdated follow-up
- **AND** the stored message remains available in the existing authorized history
