## Why

Jait's terminal chat (`packages/cli`) currently lacks core interactive workflows and multi-pane workspace capabilities: tool approvals (`approval_required`) and agent questions (`user_question`) direct the user back to the browser, `/resume` clears the transcript instead of replaying prior messages, local terminals terminate when `jait-gateway` restarts, multiple terminal viewers fight over PTY dimensions without flow control, and TUI agent guidance depends on a dev-only local MCP sidecar (`scripts/ui-guide.mjs`) limited to `/settings`.

## What Changes

1. **Immediate CLI & Terminal Chat Parity (`packages/cli` + `packages/gateway-rust/src/routes/terminal_chat.rs`)**
   - Add inline tool-approval (`approve`, `approve-forever`, `reject`) and `user.ask` question prompts directly inside interactive terminal chat, scoped safely for both local gateway and paired-node terminal chat.
   - Replay recent session messages when starting with `--session` or switching with `/resume`.
   - Emit cryptographically signed OSC 7577 Program Resume metadata when `OSC7577_TOKEN` is present, and clear it on clean exit.

2. **Gateway-Native UI & TUI Control Protocol (`packages/gateway-rust`)**
   - Promote agent UI/TUI control into `packages/gateway-rust` over authenticated, owner-scoped WebSocket connections (`?surface=tui` / `web` / `desktop`).
   - Expose typed gateway tools (`ui.inspect`, `ui.navigate`, `ui.show`, `ui.activate`, `tui.pane`, `tui.tab`, `tui.peek`, `tui.layout`, `tui.snapshot`) from one Rust command schema.
   - Enforce Jait's safety rules in gateway code: single-client addressing, `show` vs `do` separation, human-only approvals and secret fields, `noFocus` background updates, `draftWaitMs` draft protection, dry-run `check`, and immediate user takeover.

3. **Native Rust Multi-Pane Workspace TUI (`packages/gateway-rust/crates/tui`)**
   - Add a pure-Rust MIT workspace crate (`jait-tui`) built on `ratatui`, `crossterm`, and `vt100` (behind a `TerminalEmulator` trait).
   - Provide an urgency-sorted sidebar (`blocked > error > done > working > idle`), tabbed split panes hosting Jait views (Chat, Approvals, Threads, Settings, File Preview) alongside embedded live Jait Terminal panes, an observe-only Peek overlay, a persistent per-tab floating shell, and live-reloading JSON layout/keybinding configs (`~/.jait/tui-layout.json`, `~/.jait/tui-keys.json`) with automatic last-good rollback and an unbindable emergency reset chord.
   - Implement deterministic `tui.snapshot` frame rendering so agents can verify rendered UI state without OS screen-recording permissions.

4. **Restart-Proof PTY Holder Processes & Multi-Viewer Terminal Protocol (`packages/gateway-rust`)**
   - Add decoupled user-owned PTY holder processes (`jait-pty-holder` + `surfaces/pty_holder.rs`) communicating over private `0600` Unix sockets in a `0700` runtime directory with `SO_PEERCRED` peer checks, allowing live local terminals to survive `jait-gateway` restarts/redeploys and supporting `--keep` recovery with authenticated OSC 7577 resume metadata.
   - Add backward-compatible multi-viewer terminal arbitration in `runtime/terminal_ws.rs` and `ws.rs`: `SIZE_CONTROL` leader election, `AUTOMATIC_INPUT` tagging, and bounded per-viewer credit flow control (256 KiB default window) with clean tail resync.

## Impact

- Adds MIT-licensed pure-Rust crate `packages/gateway-rust/crates/tui` and binary `jait-pty-holder`; requires no Zig toolchain and no database migrations.
- Extends `packages/cli` and `packages/gateway-rust` additively while preserving existing HTTP/WS contracts, consent gates, path boundaries, and owner isolation.
