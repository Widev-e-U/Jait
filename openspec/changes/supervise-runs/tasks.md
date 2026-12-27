## 1. Independent work streams
- [x] 1.1 Extend chat routes, settings and chat and worker controls for isolated questions
- [x] 1.2 Measure native requests in chat_turn and surface history in the web client
- [x] 1.3 Compare security workbench evidence and surface review status
- [x] 1.4 Build recovery and conclusion review from recorded message and worker activity

## 2. Integration
- [x] 2.1 Export review and assessment reports and verify offline after 1.3 and 1.4
- [x] 2.2 Limit saved and live side snapshots to text and summaries, and reconcile execution results in recovery guidance
- [x] 2.3 Review and refresh the API inventory for supervision endpoints
- [x] 2.4 Verify Rust, browser behavior and OpenSpec scenarios

## 3. Workspace supervision
- [x] 3.1 Replace permanent rows and dialog with source actions, contextual recovery and tabbed review with retry
- [x] 3.2 Open isolated parallel conversations directly from /btw and send options, with mobile back, resume and focus restoration
- [x] 3.3 Verify chat and worker behavior, keyboard, narrow layout, isolation failure and report workflows

## Verification

- Run the gateway tests with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_thread_turns --no-fail-fast -- supervision_ question_fork_ session_fork_ explicit_ask_mode_only`. These cover snapshot contents, ownership, follow-ups, cancellation, provider and tool restrictions, recovery, diagnostics, evidence changes and legacy forks.
- Run `bun run test:e2e:ui run-review.spec.ts --project=chromium` for desktop and mobile layouts, side questions, restoration, failed isolation, evidence labels, assessment decisions and offline verification. The browser fixtures use mocked gateway responses.
- Run `bun run test apps/web/src/lib/run-review.test.ts` for recovery guidance, deferred results and manifest failures. Verify a downloaded report with `node scripts/verify-report.mjs <file>` and confirm that changing an entry causes exit code 1.
- Validate the change with `openspec validate supervise-runs --strict` and the HTTP inventory with `node packages/gateway-rust/tooling/api-inventory.mjs --check`.

## 4. Failure visibility
- [x] 4.1 Classify terminal errors and test redaction
- [x] 4.2 Remove standalone review shortcut and verify menu access
- [x] 4.3 Balance visible composer action gaps and verify touch targets, menu access and alignment with and without voice input.
- [x] 4.4 Restore the original mobile paperclip-to-microphone gap and check that the actions menu matches it before Send and Stop.
- [x] 4.5 Center the dots within the actions button and verify the open and closed states with and without voice input.
- [x] 4.6 Restore the standard 16 px mobile icons and verify size, spacing and centering with the menu open and closed.
