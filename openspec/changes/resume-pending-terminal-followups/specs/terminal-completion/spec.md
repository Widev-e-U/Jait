## ADDED Requirements

### Requirement: Resume an undelivered terminal result after restart

The Rust gateway SHALL durably track each eligible background terminal result until the owning chat accepts delivery or the work is superseded. Restart recovery SHALL use normal chat admission and the current owner's recorded selection without executing a terminal command.

#### Scenario: The dispatcher stops before a waiting chat gets its result

- **GIVEN** a chat has finished its turn while waiting for a background command
- **WHEN** the command exits and the gateway saves its receipt after the dispatcher closes
- **THEN** a fresh gateway starts one internal continuation with the execution reference and recorded outcome
- **AND** an unavailable exit code requires verification and does not imply success
- **AND** no new user message, raw command or output is added by restart recovery

#### Scenario: An admitted follow-up spans another restart

- **WHEN** the follow-up request and its turn record commit
- **THEN** its pending terminal delivery is consumed in that transaction
- **AND** another restart uses only normal interrupted-turn recovery for an unfinished follow-up

#### Scenario: The result already has a consumer

- **WHEN** a saved loop owns the chat, an active turn accepts the notification, or a terminal watcher is cancelled
- **THEN** a restart does not start an extra terminal follow-up

#### Scenario: A delivery becomes obsolete or ineligible

- **WHEN** the owner stops the chat or submits a new request before the pending follow-up starts
- **THEN** the old delivery cannot start on restart
- **AND** an inactive or transferred session, missing output or missing provider selection cannot authorize a follow-up

#### Scenario: Admission is unavailable

- **WHEN** the owning chat is busy during recovery
- **THEN** the result stays pending for a later sweep without using an attempt
- **AND** repeated failed starts are bounded and other eligible chats can proceed
