## ADDED Requirements

### Requirement: Honor a chat owner's stop across restart recovery

The Rust gateway SHALL durably withdraw recovery eligibility for the work targeted by an authorized chat stop before acknowledging it. It SHALL preserve the chat history, keep stale controls from stopping a successor, and apply normal restart recovery to other eligible work.

#### Scenario: The owner stops queued recovery

- **GIVEN** an active owned chat has a saved retry and no active turn
- **WHEN** the owner stops the chat
- **THEN** the gateway removes that retry before acknowledging stop
- **AND** a later recovery sweep or process restart does not continue that saved turn

#### Scenario: A stop races an in-flight start

- **GIVEN** a recoverable chat turn or recovery attempt is being admitted or has started
- **WHEN** the owner stops it before the live terminal frame becomes durable
- **THEN** the gateway signals the live turn and durably removes its retry
- **AND** a start already in progress cannot restore eligibility after the stop

#### Scenario: A different user tries to stop recovery

- **GIVEN** a chat has pending recovery
- **WHEN** a caller without ownership sends a stop for that chat
- **THEN** the gateway refuses the stop
- **AND** the retry remains eligible under its original owner

#### Scenario: A promoted successor has replaced the selected turn

- **GIVEN** Stop and steer names a queued successor and the selected turn is no longer active
- **WHEN** an earlier stop reaches the gateway after that successor has started
- **THEN** the successor and its own recovery eligibility are preserved

#### Scenario: A normal interruption remains eligible

- **GIVEN** a live eligible turn is interrupted by gateway shutdown without an owner stop
- **WHEN** the gateway starts again
- **THEN** the saved turn remains eligible for normal recovery under its original owner, selection and attempt limits
