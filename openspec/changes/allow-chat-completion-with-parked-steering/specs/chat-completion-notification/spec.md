## ADDED Requirements

### Requirement: Preserve ordinary completion notifications with parked steering

The Rust gateway SHALL consider ordinary queued work when deciding whether to suppress a completed chat’s notification. Guidance still marked as pending for steering SHALL remain parked and SHALL NOT by itself suppress the notification.

#### Scenario: Only parked steering remains

- **WHEN** a chat completes successfully and its saved queue contains only pending steering entries
- **THEN** the gateway sends the normal completion notification to eligible owner devices
- **AND** the parked guidance remains available without starting a new turn

#### Scenario: Ordinary work remains queued

- **WHEN** a chat completes and the saved queue contains another ordinary request, including when parked steering also exists
- **THEN** the gateway preserves the existing suppression behavior

#### Scenario: The session is outside the viewer's authority

- **WHEN** a different user watches for the completed chat’s notification
- **THEN** the gateway does not disclose the notification or its pending guidance
