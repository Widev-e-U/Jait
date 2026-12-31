## ADDED Requirements

### Requirement: Check gateway provider identity at listing consumption

The native gateway SHALL emit a probed row only if the caller can still resolve the same adapter when the deferred listing is consumed.

#### Scenario: An ID is reused while account reads finish
- **WHEN** another adapter replaces the probed adapter before consumption, even for the same owner
- **THEN** the former row is omitted

#### Scenario: A provider disappears or changes hands
- **WHEN** the registry removes the provider or assigns its ID to a different owner before consumption
- **THEN** the original caller receives no row for it

#### Scenario: Adapters remain registered
- **WHEN** visible providers remain unchanged
- **THEN** their rows retain their original order and authentication results
