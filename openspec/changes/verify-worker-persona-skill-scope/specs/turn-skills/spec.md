## ADDED Requirements

### Requirement: Rust worker skill selection respects the persona scope

Rust worker skill selection SHALL restrict pinned and automatically selected
skills to the stored persona allow-list when the persona has a restricted list.

#### Scenario: An out-of-scope bundled workflow matches a worker turn

- **GIVEN** a worker persona that allows calendar and debugging and enabled calendar and email skills
- **WHEN** a thread pins both calendar and email, or an unpinned message asks to check the email inbox
- **THEN** the worker SHALL omit email instructions
- **AND** an unpinned calendar request SHALL still load the calendar instructions

#### Scenario: A worker explicitly selects no skills

- **GIVEN** the same persona and a thread with an empty list of skill pins
- **WHEN** the worker receives a message matching an enabled bundled skill
- **THEN** the worker SHALL select no skills

#### Scenario: Saved worker pins reach the model

- **GIVEN** calendar and email are bundled and both pinned on a worker thread
- **WHEN** a worker limited to calendar and debugging starts a turn
- **THEN** the model request SHALL include calendar guidance and omit email guidance
- **AND** a control worker with access to all skills SHALL receive both
