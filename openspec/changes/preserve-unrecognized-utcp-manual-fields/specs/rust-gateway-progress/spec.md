## ADDED Requirements

### Requirement: Preserve unrecognized UTCP manual fields

Rust SHALL reject a plain replacement when the matching saved manual contains any unrecognized top-level field. The gateway SHALL leave the public writer disabled.

#### Scenario: An existing setting cannot be represented

- **GIVEN** an authenticated local owner chat and an owned target with an unrecognized field
- **WHEN** a plain replacement is proposed
- **THEN** no consent request is opened, even when the value is null
- **AND** the stored bytes remain unchanged

#### Scenario: An extension appears during a wait

- **WHEN** an unrecognized field appears on the approved target before the commit lock is acquired
- **THEN** the locked validation returns no candidate and preserves the changed file

#### Scenario: A different manual has an extension

- **WHEN** the matching manual has only supported fields and a different manual has unrecognized fields
- **THEN** an otherwise eligible one-time decision can still produce the exact reviewed candidate without writing
- **AND** no prior tool approval transfers to the proposal
