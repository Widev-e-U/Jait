## ADDED Requirements

### Requirement: Independent side questions
The gateway and UI SHALL support separate tool-free question sessions about chats and workers.

#### Scenario: Ask during work
- **WHEN** an owner asks about an active chat or worker
- **THEN** the answer uses a frozen snapshot, supports follow-ups after refresh and can be stopped without cancelling the source

#### Scenario: Unsafe provider or foreign source
- **WHEN** isolation or ownership cannot be established
- **THEN** refuse access or execution

### Requirement: Automatic recovery
The system SHALL reconstruct a recovery checkpoint from durable activity without a final model response.

#### Scenario: Interrupted run
- **WHEN** a run stops at a limit, failure, cancellation or restart
- **THEN** show progress, unfinished tasks, outstanding operations, evidence, verification gaps and a next step without replaying actions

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

### Requirement: Portable reports
Users SHALL be able to export results and evidence and check integrity offline.

#### Scenario: Altered report
- **WHEN** a report or entry is missing, malformed or changed against its manifest
- **THEN** verification fails and a successful check only claims consistency
