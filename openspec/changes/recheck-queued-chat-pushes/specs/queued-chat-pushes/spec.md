## ADDED Requirements

### Requirement: Recheck saved chat alerts before mobile dispatch

The Rust gateway SHALL send a queued saved chat notification only when the selected device is still enabled for the same owner and token and the same unread alert remains visible to that owner. It SHALL preserve synchronized read events for eligible devices.

#### Scenario: An unread result remains current

- **WHEN** a queued reply, generic failure or loop alert still matches the owner's unread chat notification at dispatch
- **THEN** send the existing payload with the same ID, replacement ID and chat link to the enabled owner device
- **AND** keep preview text out of stored read state

#### Scenario: The alert is read or superseded

- **WHEN** the alert is read or replaced while waiting for credentials
- **THEN** suppress the stale mobile alert without changing the saved state
- **AND** allow a read event to reach the owner's eligible device

#### Scenario: A registration changes

- **WHEN** a selected device is disabled, unregistered, transferred or given a different token before dispatch
- **THEN** send neither a chat alert nor a read event to that stale registration
- **AND** leave the current registration intact

#### Scenario: The chat or its receipt cannot be confirmed

- **WHEN** the session is deleted or reassigned, the saved notification belongs to someone else, the identity is missing or malformed, or the lookup fails
- **THEN** suppress the alert and preserve other chat and device state

#### Scenario: A different delivery path uses the same payload builder

- **WHEN** an independent user notification is sent without a saved chat identity
- **THEN** retain its existing delivery contract without requiring a chat receipt
