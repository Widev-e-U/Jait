## ADDED Requirements

### Requirement: Honor accepted prompt edits when replaying a native chat

The gateway SHALL exclude the superseded turn and its saved suffix from native transcript reconstruction and future native model history. It SHALL preserve the journal, earlier turns, later accepted work and existing authority checks.

#### Scenario: An owner replaces a prompt

- **WHEN** an authorized owner restarts from a saved user turn and sends a corrected prompt
- **THEN** the restart response and subsequent history omit the discarded prompt and answer
- **AND** the next provider request includes the retained dialogue and correction without the discarded dialogue or its tool frames

#### Scenario: The transcript is rebuilt after repeated edits

- **WHEN** a chat has multiple accepted edits and new events or a full rebuild follows
- **THEN** exclude every discarded interval while retaining later events outside the intervals and their original order
- **AND** keep unrelated sessions, retained search results and original journal records intact

#### Scenario: Authority, anchoring or storage fails

- **WHEN** an edit is unauthorized, the native user event is ambiguous or a write fails
- **THEN** leave the original replay and message selection unchanged
- **AND** do not substitute another prompt by content or grant access to evidence

#### Scenario: A discarded prompt supplied a checkpoint

- **WHEN** a checkpoint references the discarded suffix and the model context is rebuilt
- **THEN** no superseded instruction enters the request through the checkpoint

#### Scenario: A chat has no superseded events

- **WHEN** the session has no edit marker or contains only legacy messages
- **THEN** preserve existing import, projection, budgeting and owner checks
