## ADDED Requirements

### Requirement: Apply paired steering to an authorized running team assignment

The Rust gateway SHALL admit a queued owner correction to a paired team Thread only when its prior turn, provider session, running delivery, delegated scope and current authority match. It SHALL preserve the delivery and record a passive applied notice in the authorized room in the same commit as the follow-up admission.

#### Scenario: An owner redirects a paired team assignment

- **GIVEN** a paired provider is running a turn for a team delivery
- **WHEN** the owner queues a correction and the provider acknowledges completion
- **THEN** admit the follow-up under the original delivery after finalizing the prior reply
- **AND** publish one applied notice without correction text, attachments or private Thread details
- **AND** settle the delivery through the follow-up's ordinary outcome

#### Scenario: Authority changes before the paired follow-up is admitted

- **WHEN** a newer stop, changed provider binding, revoked node permission or changed team handoff makes the queued correction stale
- **THEN** do not admit or dispatch that follow-up or write an applied notice
- **AND** preserve newer state and any independent deliveries

#### Scenario: The paired provider finishes but follow-up preparation fails

- **WHEN** the gateway cannot commit the follow-up after the prior provider acknowledges completion
- **THEN** apply ordinary guarded settlement only to the same still-current prior turn
- **AND** do not leave that turn running solely because the queued correction could not be admitted

#### Scenario: A standalone paired Thread is steered

- **WHEN** an authorized owner queues a correction on a paired Thread with no team delivery
- **THEN** preserve queue response and non-overlapping provider dispatch
- **AND** do not create a team notice
