## ADDED Requirements

### Requirement: Live chat guidance
The gateway SHALL supply model and provider appropriate instructions to interactive chat and thread turns while preserving authority boundaries.

#### Scenario: Native model or external session starts
- **WHEN** a tool-enabled chat starts or recovers on a fresh session
- **THEN** its provider receives applicable tool guidance, screenshot and GIF selection rules, output conventions, active mode and bounded user and project instructions

#### Scenario: Live external session continues
- **WHEN** an external session is reused
- **THEN** unchanged session guidance is not duplicated and changes to instructions or scope take effect on the next turn

#### Scenario: Recording becomes unavailable
- **WHEN** a provider session continues after browser recording is disabled
- **THEN** it receives updated instructions that retain authorized screenshots and omit the recording workflow

#### Scenario: Restricted request
- **WHEN** the request is isolated, read-only or delegated
- **THEN** guidance respects its scope and retains applicable mode and role constraints

### Requirement: Browser evidence in chat
The gateway and chat SHALL preserve the inline presentation of completed browser evidence.

#### Scenario: An authorized interaction recording completes
- **WHEN** a browser recording returns a GIF in the active project's artifacts
- **THEN** the authenticated session can load it as image/gif and the web chat keeps its tool group expanded

#### Scenario: An image is ready outside the shared preview
- **WHEN** a full native or external turn needs to show a verified project screenshot or GIF that no tool card has shown
- **THEN** its instructions explain inline Markdown with a project-relative path, respect browser sharing and avoid recommending unavailable image tools or duplicating a displayed image

### Requirement: Delegation protocol
The gateway SHALL tell specialists how to report outcomes.

#### Scenario: A parent delegates
- **WHEN** a specialist receives a task
- **THEN** it receives the delegated scope and all supported result markers with their meanings

### Requirement: Recovery evidence
The gateway SHALL distinguish command outcomes from secret values in provider evidence.

#### Scenario: Command verification survives recovery
- **WHEN** a provider is replaced after a failed command
- **THEN** the structured record preserves the integer exit code already shown in the summary and continues to redact secrets and nonnumeric codes
