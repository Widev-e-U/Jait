## ADDED Requirements

### Requirement: Independent side questions
The gateway and UI SHALL support separate tool-free question sessions about chats and workers.

#### Scenario: Ask during work
- **WHEN** an owner asks about an active chat or worker
- **THEN** the answer uses a frozen snapshot, supports follow-ups after refresh and can be stopped without cancelling the source

#### Scenario: Freeze a chat with tools
- **WHEN** a chat contains saved or streaming tool calls and private reasoning
- **THEN** the side session copies conversation text and bounded tool summaries without raw calls, segments, context metadata or private reasoning

#### Scenario: Shortcut during a turn
- **WHEN** a user submits a plain `/btw` question in an existing chat or worker
- **THEN** offer it in the side panel without steering, queueing or sending it to the original run

#### Scenario: Legacy question forks
- **WHEN** an existing client requests a default question fork without the side flag
- **THEN** the native model receives the same enabled tools as explicit Ask mode and cannot use disabled or write tools

#### Scenario: Unsafe provider or foreign source
- **WHEN** isolation or ownership cannot be established
- **THEN** refuse access or execution

### Requirement: Workspace supervision
The UI SHALL keep normal chat and worker composers free of dedicated review rows and support non-modal review and questions.

#### Scenario: Inspect a run
- **WHEN** a user chooses Review run in chat or thread actions
- **THEN** a pane shows Overview, Evidence, Context and report controls, distinguishes loading from missing data and offers retry on failure

#### Scenario: Ask directly
- **WHEN** a user submits a plain side question from the send menu or with /btw
- **THEN** open the isolated conversation directly without a confirmation dialog, keep the desktop source interactive and preserve the draft if isolation fails

#### Scenario: Return and reopen
- **WHEN** a user closes the pane or goes back in a narrow workspace
- **THEN** restore focus to the source, retain its draft and allow resuming the question after reload

#### Scenario: Review an interruption
- **WHEN** a run fails, is interrupted or reaches its limit
- **THEN** offer Review progress alongside the affected run's status or recovery controls

### Requirement: Automatic recovery
The system SHALL reconstruct a recovery checkpoint from durable activity without a final model response.

#### Scenario: Interrupted run
- **WHEN** a run stops at a limit, failure, cancellation or restart
- **THEN** show progress, unfinished tasks, outstanding operations, evidence, verification gaps and a next step without replaying actions

#### Scenario: An execution finishes
- **WHEN** a launch yields and a later check records an exit for the same execution
- **THEN** the checkpoint uses the final result for next steps, including after reload, and preserves both observations for review when loaded

### Requirement: Context diagnostics
The system SHALL show numeric request history and distinguish unavailable data.

#### Scenario: Model request changes
- **WHEN** requests include instructions, messages, tools or compaction
- **THEN** show observed composition, tool cost, growth and compaction savings without adding prompt text to telemetry

### Requirement: Reviewable conclusions
Users SHALL be able to inspect supporting and conflicting evidence and see stale decisions.

#### Scenario: Evidence changes
- **WHEN** material evidence for a dismissed or accepted finding changes
- **THEN** preserve the decision, flag it until reviewed and ignore volatile identifiers and timestamps

#### Scenario: Review an answer
- **WHEN** an answer follows tool calls
- **THEN** distinguish successful, failed and unverified evidence and allow inspection without asserting semantic proof

#### Scenario: An annotated answer changes
- **WHEN** a reviewer reopens an annotated answer in the same tab
- **THEN** restore judgments only for matching evidence and answer content and flag changes for review

### Requirement: Portable reports
Users SHALL be able to export results and evidence and check integrity offline.

#### Scenario: Local verification
- **WHEN** a reader selects a report in the UI or uses the standalone verifier
- **THEN** check all entries locally, show integrity status and never upload the file

#### Scenario: Altered report
- **WHEN** a report or entry is missing, malformed or changed against its manifest
- **THEN** verification fails and a successful check only claims consistency

### Requirement: Safe failure reporting
The gateway SHALL persist distinct, sanitized failure messages and the composer SHALL avoid a dedicated review row.

#### Scenario: Provider disconnects
- **WHEN** the provider connection closes before the reply arrives
- **THEN** the saved error identifies the disconnect without exposing private details

#### Scenario: Composer actions are visible
- **WHEN** a chat or thread shows the actions menu alongside attachments, voice input and Send or Stop
- **THEN** on mobile the original gap of about 23 CSS pixels between the paperclip and microphone is preserved, and the microphone, actions menu and primary button have matching visible gaps
- **AND** the touch targets remain separate with or without voice input

#### Scenario: Standard mobile icon size
- **WHEN** the mobile composer shows Chat actions beside Send or Stop, with the menu open or closed
- **THEN** the paperclip, microphone when present and three dots each use the standard 16 by 16 CSS pixel icon size

#### Scenario: The actions menu opens
- **WHEN** a user opens the actions menu with a tap, click or keyboard
- **THEN** the three dots remain centered horizontally and vertically inside the highlighted button
- **AND** closing the menu with Escape returns focus to the same button without moving its icon

#### Scenario: Review after failure
- **WHEN** a chat has an error already shown in the transcript
- **THEN** review remains accessible in actions without a standalone review row
