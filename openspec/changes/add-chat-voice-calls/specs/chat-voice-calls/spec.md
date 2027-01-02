## ADDED Requirements

### Requirement: Call the current chat
The web chat composer SHALL offer a keyboard-accessible call action after attachments and before dictation where present. It SHALL preserve the draft and send spoken turns only to the selected conversation.

#### Scenario: Call an existing chat
- **WHEN** the user starts a call and finishes speaking
- **THEN** the globe shows the call phase, the turn uses that session and its provider and the matching reply is spoken once

#### Scenario: Call a saved agent
- **WHEN** the user calls a saved agent in a direct conversation
- **THEN** the call shows that person's animated avatar and uses that person's conversation and profile

#### Scenario: Call from the Agents page
- **WHEN** the caller speaks to a saved agent on its Chat tab
- **THEN** the agent replies through its own thread and subsequent turns continue in that thread

#### Scenario: Call from an empty chat
- **WHEN** the first voice turn creates a chat
- **THEN** the call follows the created session and subsequent turns use it

### Requirement: Team conversation
Team calls SHALL use current room membership and real replies with identifiable speakers and distinct voice settings.

#### Scenario: Ask for team updates
- **WHEN** the user addresses the team about current work or next steps
- **THEN** active participants receive the message in the room and their new replies play in sequence with the speaking agent identified

#### Scenario: Wait for an agent
- **WHEN** a team member has answered and one agent is still working
- **THEN** the panel identifies the remaining agent, lets the caller skip speech, and plays matching late replies only once

#### Scenario: Ask a named agent
- **WHEN** a caller addresses one member by name
- **THEN** the delivery is addressed to that member and old or unrelated messages are not read aloud

#### Scenario: Address a paused or ambiguous member
- **WHEN** the caller names a paused member or gives a name shared by multiple members
- **THEN** the call explains how to address the next question and stays available without posting to the room

### Requirement: Control capture and playback
Calls SHALL support mute, retry, hangup and reduced motion and prevent concurrent microphone sessions.

#### Scenario: Mute or end during a pending turn
- **WHEN** the caller mutes while speaking or ends the call before transcription finishes
- **THEN** the discarded input is never posted and hangup releases audio resources and stops further playback

#### Scenario: Hang up while the first chat is being created
- **WHEN** the caller ends the call before the session creation response arrives
- **THEN** the request cannot activate a new conversation or post the pending spoken text and the typed draft remains available

#### Scenario: Switch conversations or lose access
- **WHEN** the initiating conversation closes or changes, or the user signs out
- **THEN** the call ends without routing late speech to a different conversation

#### Scenario: Audio unavailable
- **WHEN** microphone access, speech playback or transcription fails
- **THEN** the panel provides a recoverable error and retry does not resubmit a previous turn

#### Scenario: Mobile and reduced motion
- **WHEN** the user minimizes and restores a call on a narrow device with reduced motion
- **THEN** the caller can still identify the current speaker and reach mute and end without relying on motion
