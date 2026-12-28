## ADDED Requirements

### Requirement: Accept a UTF-8 marker in Floorplan status artifacts

The authenticated Rust Floorplan status endpoint SHALL accept a single
leading UTF-8 byte order mark in the scoped scan, architecture, or graph JSON
artifact. It SHALL preserve the existing response fields and fallback behavior
when an artifact is missing or invalid.

#### Scenario: An editor writes a marked Floorplan artifact

- **WHEN** a scoped scan, architecture, or graph JSON artifact begins with one UTF-8 byte order mark
- **THEN** the gateway reports the same status fields it would report from the equivalent unmarked artifact

#### Scenario: A marked Floorplan artifact is malformed

- **WHEN** a scoped JSON artifact has repeated markers or contains malformed JSON
- **THEN** the corresponding status fields continue to use their existing fallback values
