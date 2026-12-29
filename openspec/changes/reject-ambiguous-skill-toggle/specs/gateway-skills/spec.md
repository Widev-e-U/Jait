## ADDED Requirements

### Requirement: Skill preferences have one unambiguous enabled value

The gateway SHALL reject repeated decoded top-level enabled fields before changing a skill.

#### Scenario: An ambiguous toggle would disable an enabled skill

- **WHEN** a signed-in caller repeats enabled literally or with an equivalent escape
- **THEN** the gateway SHALL return HTTP 400 and the full skill record SHALL remain unchanged

#### Scenario: Nested metadata uses the same name

- **WHEN** a signed-in caller supplies one Boolean enabled value with another under metadata
- **THEN** the gateway SHALL apply only the top-level value
- **AND** ordinary toggles, ignored non-Boolean values and missing skill errors SHALL retain their behavior
