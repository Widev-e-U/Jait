## ADDED Requirements

### Requirement: Calendar responsibility snapshots are consistent

The native calendar responsibility source SHALL reject a snapshot containing conflicting eligible items with the same event identifier.

#### Scenario: An eligible calendar event has two different projections

- **WHEN** a provider snapshot includes an eligible event identifier with different projected evidence
- **THEN** the gateway treats the snapshot as unavailable, regardless of item order
- **AND** the existing calendar cursor is preserved without ingesting work from the snapshot

#### Scenario: An eligible calendar event is repeated identically

- **WHEN** a provider snapshot repeats an eligible event with identical projected evidence
- **THEN** the gateway processes the event once
