## ADDED Requirements

### Requirement: Chat call dictation has a reviewed gateway request

The client inventory SHALL account for the one authenticated call transcription request and preserve the original voice route and its binary test.

#### Scenario: An active call sends a turn

- **WHEN** a caller supplies a synthetic audio turn and session
- **THEN** the request uses POST at the active gateway's transcription path with the session and the chat dictation flag
- **AND** cancellation is passed to the transport and a prior cancellation prevents the request

#### Scenario: The caller drifts

- **WHEN** the endpoint expression, method or request count changes
- **THEN** the inventory or its regression tests SHALL fail until the change is reviewed
- **AND** the original dictation caller and existing voice binary test remain linked
