## ADDED Requirements

### Requirement: Apply a question resolution immediately in chat

The chat list and transcript SHALL stop showing a resolved Q&A request as waiting when the authenticated client receives its resolution or its own submission succeeds. The update SHALL be scoped to the matching session and request.

#### Scenario: Another client answers while a tool is waiting
- **WHEN** a matching submitted event arrives before the session wait clears or the next tool result arrives
- **THEN** the pending card shows the answered state and that question no longer holds the chat in the waiting state
- **AND** the actual answer replaces the interim status when the tool returns

#### Scenario: The user answers locally
- **WHEN** the server accepts the user's submission
- **THEN** the card shows the accepted answers even if the socket event is delayed or already arrived
- **AND** a duplicate event does not remove those answers

#### Scenario: The submission fails
- **WHEN** the server rejects an answer and no resolution arrives
- **THEN** the user can retry and the card remains pending

#### Scenario: Separate requests remain independent
- **WHEN** one question is cancelled, expires or is answered
- **THEN** other questions, other sessions and non-question waits are unchanged
- **AND** cancellation and expiry do not appear as successful answers
