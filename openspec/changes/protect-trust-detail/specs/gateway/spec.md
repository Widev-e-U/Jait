## ADDED Requirements

### Requirement: Prevent storage of individual trust levels
The gateway SHALL require authentication and send Cache-Control private, no-store for successful individual trust level reads.

#### Scenario: Signed-in callers read a shared action
- **WHEN** a caller reads file.write and another reads it after a reset
- **THEN** both responses forbid storage and the second returns the reset state

#### Scenario: Anonymous trust detail
- **WHEN** an anonymous caller requests a trust level
- **THEN** the gateway returns 401 without action data or counts
