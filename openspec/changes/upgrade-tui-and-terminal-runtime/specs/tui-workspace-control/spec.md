## ADDED Requirements

### Requirement: Inline terminal approvals, questions, session replay and resume

Interactive terminal chat SHALL let the authenticated user inspect and decide pending tool approvals, answer pending `user.ask` questions, view replayed transcript history on `/resume` or `--session`, and emit authenticated OSC 7577 resume metadata when `OSC7577_TOKEN` is set.

#### Scenario: A tool requires approval during terminal chat

- **WHEN** an SSE turn emits `approval_required` in interactive terminal chat
- **THEN** the TUI displays the tool name, arguments, and risk level inline with explicit human choices to approve once, approve forever when eligible, or reject
- **AND** selecting a choice calls the authenticated consent API and resumes the turn without opening the browser

#### Scenario: An agent asks a structured question during terminal chat

- **WHEN** an SSE turn emits `user_question` in interactive terminal chat
- **THEN** the TUI renders each question's options and optional freeform input inline
- **AND** submitting or cancelling calls the authenticated user-question API for that session

#### Scenario: Resuming an existing session

- **WHEN** the user runs `/resume` or starts CLI chat with `--session <id>`
- **THEN** the CLI loads recent messages from the gateway and renders prior user and assistant turns in the transcript
- **AND** emits a signed OSC 7577 sequence referencing `--session <id>` when `OSC7577_TOKEN` is present

### Requirement: Gateway-native, single-client UI and TUI control

The Rust gateway SHALL provide authenticated, owner-scoped UI and TUI control tools (`ui.inspect`, `ui.navigate`, `ui.show`, `ui.activate`, `tui.pane`, `tui.tab`, `tui.peek`, `tui.layout`, `tui.snapshot`) targeting only the selected client while enforcing draft protection, `show`-vs-`do` separation, human-only approvals, and instant user takeover.

#### Scenario: Agent inspects and snaps a connected TUI without stealing focus

- **WHEN** an authorized agent invokes `tui.pane` with `noFocus: true` followed by `tui.snapshot`
- **THEN** the connected TUI opens the pane without moving keyboard focus and returns a deterministic rendered text snapshot of the current frame
- **AND** another user's connected client can never be addressed or inspected

#### Scenario: User is actively typing when an agent attempts a disruptive UI action

- **WHEN** the connected client reports an active draft or recent typing and an agent calls `ui.navigate` or `tui.pane(send)`
- **THEN** the gateway waits up to `draftWaitMs` for the draft to clear or returns a `DRAFT_ACTIVE` error when `draftWaitMs` is zero
- **AND** unsaved user text is never overwritten

#### Scenario: Agent attempts to activate an approval or secret control

- **WHEN** an agent calls `ui.activate` or `tui.pane(send)` targeting a consent approval, question submission, or secret input
- **THEN** the gateway rejects the request before dispatching to the client
- **AND** the pending approval remains strictly human-controlled

#### Scenario: User takes over during guidance

- **WHEN** the user presses Escape or navigates manually while a guided step is active
- **THEN** the client clears all guide cues, sends `ui.control.takeover`, and the gateway cancels pending control requests and discards late replies

### Requirement: Native Rust multi-pane workspace TUI with safe layout reload

The `jait-tui` crate SHALL render an urgency-sorted sidebar, tabbed split panes hosting Jait views and live embedded terminals, an observe-only Peek overlay, a persistent per-tab floating shell, and live-reloading JSON layout and keybinding configs with automatic rollback and an unbindable reset key.

#### Scenario: Sidebar sorts items by urgency without relying solely on color

- **WHEN** multiple sessions, threads, and approvals are active
- **THEN** the sidebar orders items strictly by `blocked > error > done > working > idle` with distinct text badges readable under `NO_COLOR=1`

#### Scenario: Invalid layout or keybinding JSON is saved

- **WHEN** an edited `tui-layout.json` or `tui-keys.json` fails validation
- **THEN** `jait-tui` retains the last known good configuration, displays a diagnostic warning, and keeps the unbindable reset shortcut active to restore defaults
