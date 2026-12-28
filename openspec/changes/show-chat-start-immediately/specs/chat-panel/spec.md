## ADDED Requirements

### Requirement: Immediate chat startup feedback
The chat list SHALL show a pending local send as running as soon as its session ID is available.

#### Scenario: First message
- **WHEN** a draft becomes a session and its first send begins
- **THEN** its row shows running before the gateway broadcasts the start, even after switching panels

#### Scenario: Gateway takes ownership
- **WHEN** the server confirms streaming and later reports completion
- **THEN** the indicator follows those events even if the send response arrives later

#### Scenario: No turn starts
- **WHEN** a send fails, is cancelled or is queued without a confirmed stream
- **THEN** the local indicator clears
