## ADDED Requirements

### Requirement: Steer an opted-in client
The prototype SHALL let an MCP caller discover and operate named navigation controls only on a paired surface.

#### Scenario: Show and operate
- **WHEN** a caller shows the next month control
- **THEN** Web highlights it beside chat and advances only on a separate action

#### Scenario: Terminal takeover
- **WHEN** the agent selects a model row and the user takes over
- **THEN** the selector preserves the user decision and later calls cannot move it

#### Scenario: Missing client
- **WHEN** a surface is disconnected
- **THEN** its calls fail without falling back to another client

### Requirement: Preserve chat continuity
Web SHALL preserve the draft and visibly connect the workspace to its floating position.

#### Scenario: Walk through two pages
- **WHEN** a paired agent opens Calendar, switches to Settings and returns
- **THEN** chat shrinks, stays in place during the page change and expands with the same draft

#### Scenario: Reduced motion
- **WHEN** the person prefers reduced motion
- **THEN** the transition fades without travel or scaling

#### Scenario: Control the panel
- **WHEN** an agent minimizes or restores the floating chat
- **THEN** the page stays open and pin and takeover restrictions still apply

#### Scenario: Explain terminal settings
- **WHEN** a paired agent reveals a node or folder setting
- **THEN** the selector shows the row without offering remote activation
