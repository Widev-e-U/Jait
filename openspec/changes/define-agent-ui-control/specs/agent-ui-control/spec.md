## ADDED Requirements

### Requirement: Give agents access to every user workflow

Web Jait and the terminal interface (TUI) SHALL expose every page, panel, dialog, field, command and interaction through stable names and typed operations. An authorized agent SHALL be able to discover a target, read its permitted state, navigate to it, use it and verify the outcome. The gateway SHALL enforce current scope, privacy and approval rules for every provider and delegated agent.

#### Scenario: A feature adds a drag gesture

- **WHEN** a user can reorder an item by dragging it
- **THEN** an authorized agent can identify that item, move it relative to another named item and verify the new order without coordinates or simulated keystrokes
- **AND** a missing operation or verification path counts as a coverage gap in feature review

#### Scenario: An action needs the user

- **WHEN** a direct or delegated agent reaches a protected field or a required confirmation
- **THEN** Jait hands that step to the user without exposing secrets or supplying its own approval
- **AND** dismissal, refusal or lost authority leaves the operation unexecuted

### Requirement: Separate showing from doing

Jait SHALL distinguish a request for guidance from permission to change data or settings. A guide SHALL use only the chosen window or terminal, preserve unsaved input and avoid side effects, including automatic saves. An action SHALL use the normal authorized operation and verify the resulting state before reporting success.

#### Scenario: An agent works in the background

- **WHEN** an agent completes an authorized action while the user is working elsewhere
- **THEN** the agent can report the result and offer to show it without moving the user's view
- **AND** only a request for guidance starts a walkthrough

#### Scenario: The user asks where to edit a work signature

- **WHEN** the user has two accounts and asks to see the signature field for work
- **THEN** Jait opens the correct account, reveals the field and explains what it does without editing, saving or sending anything
- **AND** another window showing the same chat stays where the user left it

#### Scenario: The user asks Jait to make the edit

- **WHEN** the user supplies a replacement and authorizes the change for the work account
- **THEN** Jait checks the account and current authority, saves through the normal operation and verifies the result for that account
- **AND** the personal account is unchanged and an uncertain result is checked before any retry

### Requirement: Keep the conversation usable beside the work

The Web client SHALL keep the same live chat, agent identity, messages and draft available across page changes in a movable, non-modal panel. Jait SHALL keep the target, keyboard focus and important actions visible. The user SHALL be able to move, pin, minimize or dismiss the panel by keyboard as well as pointer.

#### Scenario: The next control is under the chat

- **WHEN** the next step would place a highlighted control behind an unpinned panel
- **THEN** Jait moves the panel to a free position and leaves the control clickable and keyboard accessible
- **AND** the user can ask a follow-up in the same conversation without losing the page

#### Scenario: The user pins the chat or the screen narrows

- **WHEN** the user pins the panel or the available space changes
- **THEN** respect the chosen position and adjust the page around it where possible
- **AND** if both cannot fit, offer a docked or compact view with a named way back and preserve both drafts

### Requirement: Point to the exact control accessibly

Jait SHALL bring the current target into view, mark it temporarily and explain it in words. The cue SHALL follow the correct item through layout changes, stay distinct from keyboard focus and selection, and work without motion or color. It SHALL neither intercept input nor obscure a decision.

#### Scenario: The user follows a Web guide with reduced motion

- **WHEN** the user asks where to turn off automatic signatures
- **THEN** reveal **Automatically include this signature** with a stationary outline and an accessible label, without moving the caret or toggling the setting
- **AND** remove the old cue when the step changes

#### Scenario: The terminal is narrow and color is disabled

- **WHEN** the user asks where to choose a model in the TUI
- **THEN** show the relevant selector with a text marker, a short explanation and the available keys without changing the model
- **AND** let the user return to the same chat and unfinished input with the keyboard

### Requirement: Yield to the user and handle missing targets honestly

Jait SHALL let the user pause, resume, stop or take over guidance at any time. It SHALL confirm the intended client actually displayed the target. It SHALL discard obsolete steps and preserve the user's work when navigation would lose input, the target disappears or the client cannot support guidance.

#### Scenario: The user changes direction while a page loads

- **WHEN** the user navigates independently, pauses or closes the guide before the next step arrives
- **THEN** clear the highlight, leave the user's current view in place and ignore delayed navigation
- **AND** resume only at the user's request after checking the new state

#### Scenario: The target cannot be shown safely

- **WHEN** a target is missing, ambiguous or blocked by an unsaved form, or the client cannot confirm it appeared
- **THEN** stop the affected step, keep the draft, remove stale cues and explain what prevented it
- **AND** offer a supported link, named steps or a focused question without guessing a target or claiming it was shown
