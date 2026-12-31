## 1. CLI & Terminal Chat Parity

- [x] 1.1 Add signed OSC 7577 Program Resume helper (`packages/cli/src/lib/osc7577.ts`) and wire emit/clear in `chat-tui.ts` and `chat.ts`.
- [ ] 1.2 Add scoped session messages, pending consent, and user-question endpoints to `packages/gateway-rust/src/routes/terminal_chat.rs`.
- [x] 1.3 Add `getSessionMessages`, approval decision, and question submission methods + SSE event payload parsing to `packages/cli/src/lib/chat-gateway.ts`.
- [x] 1.4 Add inline `ApprovalPromptComponent` and `QuestionPromptComponent` (`packages/cli/src/lib/interaction-selector.ts`) and `/resume` history replay in `packages/cli/src/commands/chat.ts` and `packages/cli/src/lib/chat-tui.ts`.
- [x] 1.5 Add unit tests covering OSC 7577 signing/clearing, inline approvals/questions, and `/resume` transcript replay.

## 2. Gateway-Native UI & TUI Control Protocol

- [ ] 2.1 Implement `UiControlHub`, typed command/request schema, single-client owner routing, `draft_wait`, and takeover cancellation in `packages/gateway-rust/src/runtime/ui_control.rs`.
- [ ] 2.2 Implement `ui.inspect`, `ui.navigate`, `ui.show`, `ui.activate`, `tui.pane`, `tui.tab`, `tui.peek`, `tui.layout`, and `tui.snapshot` gateway tools (`packages/gateway-rust/src/tools/ui_control.rs` + `ui-control-metadata.json`) and mount in `chat_tools.rs`.
- [ ] 2.3 Wire `surface=tui` and `ui.client.register` / `ui.client.state` / `ui.control.response` / `ui.control.takeover` WebSocket handling in `packages/gateway-rust/src/ws.rs` and `runtime/application.rs`.
- [ ] 2.4 Add unit tests for owner isolation, `show`-vs-`do`, protected target rejection, `draft_wait`, and takeover cancellation.

## 3. Native Rust Multi-Pane Workspace TUI (`packages/gateway-rust/crates/tui`)

- [x] 3.1 Create `packages/gateway-rust/crates/tui` (`jait-tui`) workspace crate with `ratatui`, `crossterm`, and `vt100` behind a `TerminalEmulator` trait.
- [x] 3.2 Implement urgency-sorted sidebar (`blocked > error > done > working > idle`), tabbed split-pane tree, Jait views (Chat, Approvals, Threads, Settings, FilePreview), live Terminal panes, observe-only Peek overlay, and persistent per-tab floating shell.
- [x] 3.3 Implement live-reloading JSON layout and keybinding config manager with dry-run validation, last-good rollback, and unbindable emergency reset (`Ctrl+Alt+Shift+Esc` / `Ctrl+\`).
- [x] 3.4 Implement gateway HTTP/WS client adapter, UI/TUI control request handler, deterministic `tui.snapshot` renderer, and OSC 7501/7577 emitters.
- [x] 3.5 Wire `jait tui` subcommand delegation in `packages/gateway-rust/src/bin/jait.rs` and add headless `TestBackend` unit tests.

## 4. Restart-Proof PTY Holders & Multi-Viewer Terminal Protocol

- [ ] 4.1 Implement `packages/gateway-rust/src/surfaces/pty_holder.rs` and `packages/gateway-rust/src/bin/jait-pty-holder.rs` with detached Unix socket holders, `SO_PEERCRED` verification, 4 MiB ring buffer, `--keep` metadata, and authenticated OSC 7577 resume parsing.
- [ ] 4.2 Integrate holder-backed handles and restart reattachment into `packages/gateway-rust/src/surfaces/local_terminal.rs` while preserving existing in-process fallback.
- [ ] 4.3 Add `SIZE_CONTROL` leader arbitration, `AUTOMATIC_INPUT` tagging, and bounded per-viewer credit flow control (`terminal.credit`, `resynced: true`) to `packages/gateway-rust/src/runtime/terminal_ws.rs`, `src/ws.rs`, and `apps/web/src/components/terminal/terminal-stream.ts`.
- [ ] 4.4 Add integration/unit tests for holder disconnect/reconnect survival, OSC 7577 verification, size-leader handoff, automatic input isolation, and slow-viewer credit resync.

## 5. Verification & Visual Check

- [x] 5.1 Run TypeScript CLI & Web tests, typecheck, and lint.
- [ ] 5.2 Run Rust gateway and `jait-tui` unit/integration tests via `node packages/gateway-rust/run.mjs`.
- [x] 5.3 Render an actual visual PNG screenshot of `jait-tui` with sample workspace data to `.jait/shots/jait-tui-workspace.png` and present it to the user.
