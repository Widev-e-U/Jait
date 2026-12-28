## ADDED Requirements
### Requirement: Centered mobile composer controls
The compact chat composer SHALL center attachment and microphone icons in their buttons while preserving visual spacing.

#### Scenario: New chat with voice enabled
- **WHEN** a mobile user opens a new chat with voice input
- **THEN** the icons are centered 35px apart and the microphone center is 27px from the Send edge

#### Scenario: Voice unavailable
- **WHEN** the microphone is hidden
- **THEN** the centered attachment icon remains 29px from the primary button edge
