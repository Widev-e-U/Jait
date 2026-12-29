## ADDED Requirements

### Requirement: Publish only a current ordinary reply

The Rust gateway SHALL publish an ordinary success alert only for the current, authorized reply. It SHALL preserve the existing owner, chat link, read synchronization and parked steering behavior.

#### Scenario: An ordinary reply remains current

- **WHEN** a chat finishes normally and only parked steering remains
- **THEN** deliver the reply notification to the owner using its existing identity and link
- **AND** leave the parked guidance in the queue

#### Scenario: The session is assigned to team work

- **WHEN** a successful turn belongs to a team handoff or an assigned work session
- **THEN** skip ordinary reply summarization and notification
- **AND** leave the team delivery path unchanged

#### Scenario: A newer turn starts before the summary is ready

- **WHEN** a newer turn begins in the same chat before the old reply is recorded
- **THEN** discard the old alert even if the newer turn has already ended
- **AND** preserve the newer notification and its read state

#### Scenario: Authority or eligibility changes before the write

- **WHEN** the chat changes owner or project, is deleted, gets a changed goal, gains a team assignment or ordinary queued work, or an eligibility lookup fails before recording
- **THEN** leave the current notification unchanged
- **AND** suppress the stale socket and mobile alert
