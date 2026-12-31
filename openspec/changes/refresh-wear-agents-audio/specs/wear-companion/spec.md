## ADDED Requirements
### Requirement: Watch agent navigation
The watch SHALL offer a compact saved agent list with activity and chat access.
#### Scenario: Open a saved agent
- **WHEN** a user selects an agent with a chat session
- **THEN** its existing conversation opens
### Requirement: Watch recording
The watch SHALL start microphone capture after permission and preserve unsent recordings.
#### Scenario: Stop recording
- **WHEN** the wearer stops capture
- **THEN** the recording stays local until accepted or discarded
### Requirement: Voice conversation
The watch SHALL support successive spoken turns and explicit hangup.
#### Scenario: Receive a reply
- **WHEN** a completed reply arrives for the spoken message
- **THEN** the watch speaks it and listens again while the call remains active
#### Scenario: Leave a call
- **WHEN** the wearer ends the call
- **THEN** late results cannot restart listening
