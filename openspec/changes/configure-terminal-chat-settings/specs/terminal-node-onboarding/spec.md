## ADDED Requirements

### Requirement: Control the paired node from terminal chat
The interactive terminal SHALL open settings in place and use the paired device's existing connection controller to choose between a single session and background use without restarting chat.

#### Scenario: Inspect and cancel
- **WHEN** a node user enters `/settings` or `/settings node`, moves the highlight and cancels
- **THEN** the panel shows both lifetimes and marks the active choice, and cancellation restores the editor without saving, sending a turn or changing the connection

#### Scenario: Change the active lifetime
- **WHEN** the user applies another lifetime
- **THEN** the client saves it once, reflects the actual result in the footer and explains whether the node stays connected after terminal exit

#### Scenario: A switch fails
- **WHEN** a connection change is pending or fails
- **THEN** duplicate changes are blocked while saving, failures are shown without claiming success and the user can retry or return to chat

#### Scenario: Preserve command behavior
- **WHEN** the user pipes commands or enters `/settings node background` or `/settings node session` directly
- **THEN** the existing text and direct command flows still work without an interactive picker

### Requirement: Keep access to the folder independent
The client SHALL keep node lifetime and remembered trust independent and use the current trusted folder's existing controller for explicit changes.

#### Scenario: A one-time folder on a background node
- **WHEN** the user selects background mode with one-time trust
- **THEN** the client explains that this folder expires on exit and does not remember it automatically

#### Scenario: Choose folder access
- **WHEN** the user inspects the folder setting
- **THEN** the client identifies the folder and lets them explicitly remember it or return to one-time trust, with no change on cancellation

### Requirement: Keep terminal interaction consistent
The terminal SHALL use the Jait brand and the existing Pi layout and controls, including when color is unavailable.

#### Scenario: Configure chat from either role
- **WHEN** a user opens terminal settings
- **THEN** they can reach the existing provider, model, reasoning and chat mode controls subject to their current permissions, and a gateway chat does not offer a node lifetime change

#### Scenario: Navigate a narrow or colorless terminal
- **WHEN** the terminal is narrow or color is disabled
- **THEN** the client retains recognizable focus and current-state markers, readable shortcuts and the existing editor and footer placement

#### Scenario: Settings after a long reply
- **WHEN** a terminal user opens settings with more transcript history than fits on the screen
- **THEN** the transcript yields space to the picker and its hints, and short terminals keep the highlighted choice in view
