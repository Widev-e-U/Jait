## ADDED Requirements

### Requirement: Offline import requires a recognized sealed chat event

The Rust offline history importer SHALL require a message, stream, or terminal receipt event at the sealed log position, in addition to the existing owner, position, and payload checks.

#### Scenario: An unsupported event marks the boundary

- **GIVEN** a sealed chat boundary points to an unrecognized event kind with a JSON object payload
- **WHEN** offline checking or applying history import
- **THEN** the importer SHALL reject the boundary without registering imported messages

#### Scenario: An existing event kind marks the boundary

- **GIVEN** the owner and log position match and the boundary payload is a JSON object
- **WHEN** a message, stream, or terminal receipt event marks the boundary
- **THEN** the importer SHALL continue with the existing import checks
