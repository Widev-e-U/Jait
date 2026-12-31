# Design: Multi-Pane Agent-Controllable TUI & Resilient Terminal Runtime

## Architectural Principles

- **Clean-room MIT implementation**: Adopt high-value patterns (holder-isolated PTYs, multi-viewer size/credit arbitration, typed UI control with self-render snapshots, draft protection, declarative live-reload layouts with rollback) cleanly inside Jait's MIT codebase without copying Apache-2.0 or Zig-dependent external code.
- **Gateway owns authority**: Every UI control operation, consent decision, question submission, and terminal attachment passes through Jait's authenticated owner checks. No raw local socket is ever exposed directly to untrusted agents.
- **Fast isolated TUI iteration**: `packages/gateway-rust/crates/tui` (`jait-tui`) is a standalone workspace member with its own binary and headless `TestBackend` test suite, keeping TUI builds decoupled from `jait-gateway`'s ~7 GB compile.

## 1. CLI Parity (`packages/cli` + `routes/terminal_chat.rs`)

- `ChatGateway` parses full `approval_required` (`requestId`, `tool`, `args`, `risk`, `reason`, `canApproveForever`) and `user_question` (`requestId`, `title`, `questions`) SSE events, with fallback fetches to `/api/consent/pending/{session}` and `/api/user-questions/requests?sessionId={session}`.
- `routes/terminal_chat.rs` mounts owner- and device-scoped `/api/terminal-chat/sessions/{id}/messages`, `/api/terminal-chat/consent/...`, and `/api/terminal-chat/user-questions/...` routes verifying `scoped_session` before delegating to the existing consent/question/chat handlers.
- `packages/cli/src/lib/interaction-selector.ts` renders keyboard-accessible `ApprovalPromptComponent` and `QuestionPromptComponent` widgets inside `chat-tui.ts` (readable without color, never auto-approving).
- `packages/cli/src/lib/osc7577.ts` emits `\x1b]7577;pid=<pid>:time=<sec>:argv=<b64...>:cwd=<b64>:mac=<sha256_hex>\x1b\\` only when `OSC7577_TOKEN` is set, and emits `clear=1` on clean exit.

## 2. Gateway-Native UI & TUI Control (`src/runtime/ui_control.rs`, `src/tools/ui_control.rs`, `src/ws.rs`)

- Clients connecting to `/ws?surface=tui` (or `web`/`desktop`) register via `ui.client.register` with their capabilities (`supportsSnapshot`, `supportsPanes`, `supportsTabs`, `supportsPeek`, `supportsLayouts`, `sessionId`).
- `UiControlHub` stores connected clients indexed by `(user_id, client_id)` and enforces single-client routing:
  - Explicit `clientId` must belong to the caller's `user_id`.
  - Otherwise, resolves the unique client matching the caller's `sessionId` (or returns an explicit disambiguation error when multiple clients exist without selection).
- `UiControlCommand` is one typed Rust enum generating both the JSON tool metadata (`ui-control-metadata.json`) and WebSocket `ui.control.request` payloads:
  - `ui.inspect`, `ui.navigate`, `ui.show`, `ui.activate`
  - `tui.pane` (`list|open|split|focus|close|resize|send`)
  - `tui.tab` (`list|create|switch|rename|close`)
  - `tui.peek` (`open|close`)
  - `tui.layout` (`get|apply|reset` with `check` dry-run)
  - `tui.snapshot`
- Safety gates enforced in Rust before dispatch:
  - `ui.activate` and `tui.pane(send)` refuse protected targets (`approval.*`, `consent.*`, `secret.*`, `password.*`, `question.submit`).
  - `draftWaitMs` (clamped 0..=60_000) causes the hub to wait until the client clears `userTyping` or return `DRAFT_ACTIVE` when `draftWaitMs == 0`.
  - `ui.control.takeover` immediately cancels in-flight requests for that client and discards any late responses.

## 3. Native Rust Workspace TUI (`packages/gateway-rust/crates/tui`)

- **State & Layout Tree**: `WorkspaceState` owns `Vec<TabState>`, each containing a binary `PaneNode` split tree, focused `PaneId`, optional per-tab floating shell `TerminalPaneState`, global sidebar state (`Urgency` enum: `Blocked > Error > Done > Working > Idle`), and an observe-only `PeekOverlay`.
- **Terminal Emulation Abstraction**: `pub trait TerminalEmulator` wraps `vt100::Parser` (`Vt100Emulator`), keeping ANSI parsing, cursor tracking, and screen cell extraction swappable without Zig.
- **Config & Rollback**: `ConfigManager` loads `~/.jait/tui-layout.json` and `~/.jait/tui-keys.json`, validates via `validate_layout` / `validate_keybindings` (supporting `check: true` dry-run), keeps `last_good` snapshots in memory, rolls back automatically on reload error with a warning banner, and hard-wires `Ctrl+Alt+Shift+Esc` and `Ctrl+\` as unbindable emergency resets.
- **Self-Verification (`tui.snapshot`)**: `render_snapshot(&WorkspaceState, width, height)` renders through `ratatui::backend::TestBackend` and returns exact lines, focused pane, active tab, guide cues, and active overlays.

## 4. PTY Holder Processes & Multi-Viewer Terminal WS

- **Holder Process (`src/surfaces/pty_holder.rs` + `src/bin/jait-pty-holder.rs`)**:
  - Spawned detached (`setsid`, ignoring `SIGHUP` from gateway exit) with private runtime dir (`~/.jait/run/pty`, `0700`) and socket `<id>.sock` (`0600`).
  - Linux peer verification checks `SO_PEERCRED` UID == current effective UID.
  - Maintains the 4 MiB ring buffer, absolute byte offsets, `OSC 7577` authenticated resume tracker (using per-terminal `OSC7577_TOKEN` + SHA-256 MAC + PID ownership checks), and `--keep` record (`<id>.json`, `0600`).
  - `LocalTerminalControl` can discover & reattach live holders on startup (`reattach_live_holders`) while keeping direct in-process `LocalTerminalHandle` intact for tests and environments without the holder binary.
- **Multi-Viewer WS Arbitration (`src/runtime/terminal_ws.rs`, `src/ws.rs`)**:
  - `TerminalViewerState` tracks per-terminal subscribed clients, `size_leader: Option<String>`, viewer-requested sizes, `observe_only` flags, and optional credit windows (`flow_control: bool`, default 256 KiB).
  - `terminal.input` with `automatic: true` writes to the PTY without claiming `SIZE_CONTROL` or updating human activity.
  - `terminal.resize` from non-leader or `observeOnly` viewers records preferred geometry without fighting the active leader; leader disconnect promotes the next interactive viewer.
  - `terminal.credit` replenishes bytes; exhausted flow-controlled viewers pause without stalling fast viewers and receive a clean `resynced: true` tail catch-up when credits resume.
