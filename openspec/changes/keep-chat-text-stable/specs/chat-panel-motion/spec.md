## ADDED Requirements

### Requirement: Stable conversation text
Jait SHALL preserve the natural size of both conversation snapshots during panel resizing.

#### Scenario: Keep chat open
- **WHEN** a user leaves the main chat with Keep chat open or returns to it
- **THEN** the panel changes dimensions without stretching either snapshot

#### Scenario: Reduced motion
- **WHEN** reduced motion is enabled during navigation
- **THEN** the app uses only the existing page fade
