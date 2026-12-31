## ADDED Requirements
### Requirement: Independent Jait calls
The watch SHALL offer a regular Jait voice call independent of agent selection, with a globe reflecting the conversation state.
#### Scenario: Call Jait
- **WHEN** the wearer calls Jait from home
- **THEN** the globe and call status are visible and no saved agent is selected
#### Scenario: Small round display
- **WHEN** a caller uses a 192 dp round watch with default text size
- **THEN** the watch fits the globe, call status and full hangup button without scrolling
### Requirement: Agent call selection
The watch SHALL let the wearer call one or several saved agents, including people without a recent conversation.
#### Scenario: First call
- **WHEN** a single saved agent without a chat is called
- **THEN** the phone opens the agent's own conversation and sends the turn as that persona
#### Scenario: Shared conversation
- **WHEN** multiple agents are called
- **THEN** the phone creates a separate conversation for this call and uses only the selected speakers, without copying private messages
### Requirement: Agent voices
The watch SHALL give each saved agent a random persistent voice choice that can be changed individually.
#### Scenario: Change one voice
- **WHEN** the wearer chooses a different voice for an agent
- **THEN** subsequent single and group calls use that choice and other agents retain their own voices
### Requirement: Orderly conversation
The watch SHALL choose the next speaker by direct address, relevance and reporting hierarchy and allow only one speaker at once.
#### Scenario: General question
- **WHEN** no particular attendee is addressed and no topic suggests a specialist
- **THEN** a senior attendee leads the answer
#### Scenario: Direct address
- **WHEN** the wearer asks a named participant a question
- **THEN** only that person answers even if a manager is present
#### Scenario: Multiple replies
- **WHEN** the wearer addresses several people or asks everyone
- **THEN** one participant responds at a time and the microphone reopens only after the final utterance
#### Scenario: Mentioning other attendees
- **WHEN** a caller asks Riley what Maya and Sam decided
- **THEN** only Riley answers, while a request to hear from Maya and Sam invites both in order
#### Scenario: Speech service unavailable
- **WHEN** the installed recognition service cannot connect during a call
- **THEN** the watch releases that service and tries the system speech prompt without sending a question twice
#### Scenario: Unidentified group speaker
- **WHEN** a reply in a group call has no speaker identity or identifies a different agent
- **THEN** the watch stops the call without speaking that answer or inviting another agent
#### Scenario: Call ends
- **WHEN** a call ends or loses foreground access
- **THEN** recognition and playback stop and stale results cannot advance the conversation
