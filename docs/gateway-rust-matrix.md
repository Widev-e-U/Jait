# Jait gateway migration matrix

**762 of 762 interfaces have mapped Rust tests.** 760 public mappings and 2 private exclusions. Exclusion tests verify that private events stay off the socket.

**All-green goal · 113/1310 squares.** Each green square requires a completed, tested advantage over TypeScript. Source files, interfaces and comparisons overlap.

**334 of 545 live TypeScript files (61.28%) have a verified ledger entry and an unchanged fingerprint.** The ledger covers 545 files and marks 334 verified.

Test mappings and source reviews measure different things. Neither proves tests pass, measures lines translated or establishes readiness to switch gateways.

## Interface coverage

| Surface | TS entries | Public mappings | Private exclusions | Reference only | Missing or incomplete | Mapped % |
|---|---:|---:|---:|---:|---:|---:|
| HTTP | 556 | 556 | 0 | 0 | 0 | 100.00 |
| WebSocket | 165 | 163 | 2 | 0 | 0 | 100.00 |
| Services | 41 | 41 | 0 | 0 | 0 | 100.00 |
| **Total** | 762 | 760 | 2 | 0 | 0 | 100.00 |

Each [inventory entry](../packages/gateway-rust/docs/api-inventory.md) has equal weight. WebSocket candidates are included. Rust-only scanner hits receive no credit.

## Private events

| Candidate | Expected behavior | Rust test |
|---|---|---|
| `chat.shutdown` | The recovery checkpoint stays out of history, replay and socket hydration. | `offline_node_history_import_resumes_shutdown_once` |
| `resource.worker-changed` | The desktop refreshes node registration locally. Neither socket receives the desktop notification. | `desktop_worker_sharing_refresh_preserves_terminal_denial` |

## Open interfaces

Every interface has a mapped test.

## Source coverage

Live TypeScript files grouped by directory. “Verified” is a [ledger label](../packages/gateway-rust/native-coverage.json) with an unchanged TS fingerprint. Changed entries need fresh review. Unreviewed entries have a ledger row awaiting review. Unmapped files lack a ledger row.

| Area | Live | Verified | Changed | Implemented | Partial | Absent | Unreviewed | Unmapped |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Top level | 12 | 5 | 0 | 0 | 7 | 0 | 0 | 0 |
| bin | 16 | 1 | 0 | 0 | 11 | 0 | 4 | 0 |
| channels | 6 | 5 | 0 | 0 | 1 | 0 | 0 | 0 |
| clawhub | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| cli | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| db | 6 | 4 | 0 | 0 | 2 | 0 | 0 | 0 |
| evaluation | 3 | 3 | 0 | 0 | 0 | 0 | 0 | 0 |
| lib | 12 | 11 | 0 | 0 | 1 | 0 | 0 | 0 |
| meetings | 7 | 3 | 0 | 0 | 4 | 0 | 0 | 0 |
| memory | 4 | 4 | 0 | 0 | 0 | 0 | 0 | 0 |
| os-control | 5 | 4 | 0 | 0 | 1 | 0 | 0 | 0 |
| plugins | 4 | 4 | 0 | 0 | 0 | 0 | 0 | 0 |
| providers | 28 | 19 | 0 | 3 | 6 | 0 | 0 | 0 |
| routes | 55 | 37 | 0 | 2 | 16 | 0 | 0 | 0 |
| scheduler | 4 | 4 | 0 | 0 | 0 | 0 | 0 | 0 |
| scripts | 8 | 3 | 0 | 0 | 5 | 0 | 0 | 0 |
| security | 25 | 20 | 0 | 0 | 5 | 0 | 0 | 0 |
| services | 160 | 101 | 0 | 2 | 57 | 0 | 0 | 0 |
| sessions | 1 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| skills | 40 | 13 | 0 | 0 | 27 | 0 | 0 | 0 |
| surfaces | 15 | 8 | 0 | 0 | 7 | 0 | 0 | 0 |
| tools | 126 | 80 | 0 | 0 | 45 | 0 | 1 | 0 |
| voice | 2 | 0 | 0 | 0 | 2 | 0 | 0 | 0 |
| voice-assistant | 4 | 2 | 0 | 0 | 2 | 0 | 0 | 0 |
| **Total** | 545 | 334 | 0 | 7 | 199 | 0 | 5 | 0 |

## Where Rust improves on TypeScript

| Behavior | TypeScript | Rust | Evidence |
|---|---|---|---|
| Archived projects | [Listing](../packages/gateway/src/services/projects.ts#L126) accepts membership at the requested status. | [Listing](../packages/gateway-rust/src/services/projects.rs#L327) limits member access to active projects while preserving owner access. This agrees with the active membership rule. | [Archived list assertion](../packages/gateway-rust/tests/binary_project_membership.rs#L704) |
| Activity recipients | [Member IDs](../packages/gateway/src/services/projects.ts#L273) concatenate owner and member IDs. | [SQL UNION](../packages/gateway-rust/src/services/projects.rs#L537) deduplicates overlapping IDs. | [Binary activity test](../packages/gateway-rust/tests/binary_ws_messages.rs#L2539) confirms one message per authorized client for an owner with a stored membership. |

Performance remains unranked until [matched workloads](gateway-rust-capacity.md) establish a difference.

## Improvement log and refresh

### Cycle 1 · 2026-12-26 · Unsigned tool inputs

Rust now rejects floating-point values at or above 2⁶⁴ instead of silently converting them to the largest unsigned integer. The exact integer maximum still works.

- `node packages/gateway-rust/run.mjs test -p jait-gateway-core --lib` passed all 32 tests, including [overflow and boundary cases](../packages/gateway-rust/crates/core/src/text.rs#L183).
- The API inventory check passed. Native preflight failed with 15 unmapped files and 52 changed references. Keep the TypeScript gateway in place.
- `node tests/contract/run.mjs coverage` failed. The separate contract inventory reported 1,043 verified declarations and 3,558 pending requirements. It flagged 142 changed sources, 28 unmapped files and 41 invalid parity claims. These counts include test files and use a different inventory from the source ledger.

### Cycle 2 · 2026-12-27 · Persona subscriptions

Reviewed [TypeScript mutations and ownership](../packages/gateway/src/routes/agent-work.ts#L31). Rust now rejects unexpected mutation fields and invalid rule parameters. The owner can preview, create, list, pause and remove a webhook. Foreign accounts get 404, stale writes get 409 and lists omit the secret. Optional source availability and messenger access still need review.

- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- private_subscription_lifecycle persona_subscriptions_through_the_binary` passed both tests.
- `node packages/gateway-rust/tooling/api-inventory.mjs --write` and `--check` passed. GET and POST bring the count to 741/749. The last preflight found 52 changed references and 15 unmapped sources. Both replacement gates from cycle 1 remain unresolved.

### Cycle 3 · 2026-12-27 · Manual persona checks in review

Reviewed [the two POST handlers](../packages/gateway/src/routes/threads.ts#L1096) and [assigned-model fallback](../packages/gateway/src/services/persona-self-check.ts#L587). Rust shares reservations with scheduled checks. Manual requests now fail when no decision is available or execution would only create a placeholder. TypeScript also supports assigned-model fallback and additional decisions. These remain gaps.

- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- persona_self_check persona_profile persona_subscriptions_through_the_binary` exited 101. Four binary tests returned 400 on profile setup. The subscription test passed.
- After an interrupted compile, the rerun with the Jait fixture and a loopback decision server passed all three unit and five binary tests. [Manual route evidence](../packages/gateway-rust/tests/binary_boot_services.rs#L1070) covers owner isolation, 202 counts, overlapping checks, model failures, halted owners and the literal self-check profile ID. Both POST routes have test mappings. The scheduled service remains open.
- Native preflight still reports 52 changed references and 15 unmapped sources. The searchable HTML and Markdown reports share the same inventory.
- `node tests/contract/run.mjs coverage` exited 1 with 1,043 verified declarations and 3,558 pending requirements. Stale inventory and invalid claims still block replacement. The API inventory and matrix checks passed at 743/749.

**Next cycle** — Compare assigned-model fallback and decision handling with TypeScript and verify the scheduled runner independently.

### Cycle 4 · 2026-12-27 · Scheduled checks and direct chats

The [TypeScript snapshot](../packages/gateway/src/services/persona-self-check.ts#L332) accounts for direct chats. Rust now checks the owner and persona on the active native request before accepting a check and again before committing it.

- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_profiles_and_services --test binary_boot_services --no-fail-fast -- persona_self_check` passed two unit tests and the manual binary test. The scheduled binary test initially returned 404 for the partial SQLite fixture. After switching to authenticated profile saves, the owner saw in_progress and a foreign account got 404, but a thread was created during the direct chat (exit 101).
- The rerun passed the direct-chat deferral assertion. The scheduled binary still failed after two decisions because the saved thread never ran (exit 101). Keep the service unmapped. The last native preflight found 52 changed references and 15 unmapped sources. Contract coverage still fails.
- The LAN page reads the latest report on refresh through Traefik. Verified a trusted HTTPS response identical to the generated HTML. Chromium verified desktop and mobile layouts and filtering. Other files and unrelated hosts returned 404.

**Next cycle** — Verify deferral and supervised completion. Keep the scheduled mapping open until the binary passes. Assigned-model fallback and additional decision types remain outstanding.

### Cycle 5 · 2026-12-27 · All-green target and supervised execution

The goal is every square green. Keep all source files, interfaces and comparisons in view. For each completed item, review the TypeScript behavior, verify a concrete improvement through a focused binary test and record the evidence in `packages/gateway-rust/docs/matrix-reviews.json`. Recheck changed evidence before restoring credit. Test mappings and replacement gates remain independent.

- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_project_membership -- project_membership_is_owner_managed_and_revocable` passed. Only the archived-project membership comparison earns green. The TypeScript query allows members to list archived entries and Rust excludes them.
- `node --test packages/gateway-rust/tooling/matrix-map.test.mjs` passed two tests. The HTTPS map passed Chromium desktop and mobile filter, keyboard and search checks. The generated total is 1/1,289 green with 743/749 interfaces mapped.
- Scheduled Jait checks now request a supervised thread with no host tools. `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_profiles_and_services --test binary_boot_services --test binary_thread_routes --no-fail-fast -- persona_self_check stored_team_handoff_authority_fences_thread_settings_and_turn_admission` passed two unit and three binary tests (execution dd622e08-e744-48fd-9299-45e2066a3072). The scheduled check waited for its own chat, ran once without tools on the assigned model, persisted the answer and respected cooldown. Owner isolation and legacy handoff restrictions passed. The service now has a binary mapping. The last native preflight reported 52 changed references and 15 unmapped sources. Contract coverage failed separately with stale inventory and invalid claims.

**Next cycle** — Check assigned-model fallback and remaining decisions against TypeScript. The verified mapping covers the scheduled Jait path. Other decision types and provider fallback remain blue. Continue until all squares have reviewed advantages, retaining the replacement gates.

### Cycle 6 · 2026-12-27 · Responsibility webhook

- `node packages/gateway-rust/tooling/api-inventory.mjs --write` and `--check` passed after adding scheduled self-check evidence. `node packages/gateway-rust/tooling/matrix.mjs` and `--check` passed at 744/749. The service remains blue. Native preflight still has 52 changed references and 15 unmapped sources from the last run. Contract coverage remains blocked separately.
- Reviewed [the TypeScript webhook](../packages/gateway/src/routes/agent-work.ts#L60) and [the runner](../packages/gateway/src/services/agent-runner.ts#L26). Rust now validates event size, keys and freshness before authentication and rejects ambiguous token headers. The owner and secret are checked in the ingestion transaction.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- responsibility_webhook_and_private_runner persona_subscriptions_through_the_binary private_subscription_lifecycle private_team_contract private_source_scope` is pending. The binary exercises two simultaneous deliveries, owner-only results, paused credentials and a private model without tools. Keep both mappings open pending verification. Runner concurrency, cleanup and optional connector access need separate review.

**Next cycle** — Inspect the webhook run before assigning evidence. Keep working toward green on every square without changing the replacement gates.

### Cycle 6 result · 2026-12-27

- Execution `85432b13-867f-4f0f-abcd-278a240c69b8` passed three unit tests and the subscription binary test. The webhook timed out awaiting the model. Both TypeScript privateCompletion and Rust complete require an explicit model. Updated only the fixture to select private-test with a different backend default. The identical warm command above passed all five tests in `2d062d93-82c8-4875-b9b6-9afbcf30dbe0`.
- Mapped POST /hooks/responsibilities/:id and agentResponsibilityRunner to responsibility_webhook_and_private_runner_through_the_binary. The autonomy-enabled private_work sweep in runtime/application.rs dispatched one tool-free model request for two simultaneous deliveries. The test verified owner isolation, persisted result and note, and rejection after pause. Concurrent runner capacity, retention cleanup and optional connectors remain unverified.
- Strict OpenSpec validation, api-inventory.mjs --write and --check, matrix.mjs generation and --check, and HTTPS comparison passed in `c34e4d63-3aec-4a91-a0a7-bacaf9379599`. 746/749 mapped, 1/1289 green. Both matrix-map tests passed. `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed in `ae2b3aa5-d5da-4bb4-babe-6f50cba6adcb` with 15 unmapped files and 52 changed references. No fingerprints refreshed.
- Separate `node tests/contract/run.mjs coverage` rerun started in `0ebcafa1-21b5-4cb4-99d0-69b1ab265b4f`. Keep replacement blocked pending reconciliation.

**Next cycle** — Verify the message.system-notice candidate. The shared type declares it and chat.ts persists the display line. Check actual event delivery independently of history persistence.

Cycle 6 coverage result — Exit 1. The contract audit found 1,043 verified declarations, 3,558 pending requirements, 142 changed sources, 28 unmapped files and 41 invalid claims. This is separate from native preflight.

### Cycle 7 · 2026-12-27 · Terminal notices

- TypeScript chat.ts persists the short system line. The web client useUICommands.ts:425 checks sessionId before refreshing. Rust chat_terminal_dispatch.rs:83 publishes to the idle owner and delivers an inline frame on the active stream.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_thread_turns -- yielded_terminal_` passed all three tests in `29a8e0a7-18de-4f55-b22f-28b51caef814`. Only the idle branch observes the WebSocket type directly.
- `2f9ef2fb-7ce9-4416-924b-c1e87ec3ebf5` passed strict OpenSpec, api-inventory.mjs --write and --check, matrix.mjs generation and --check, both matrix-map tests and HTTPS comparison. 747/749 mapped, 1/1289 green. Preflight remains blocked on 52 changed and 15 unmapped sources. Contract audit remains blocked separately.

**Next cycle** — Test how desktop worker changes reach the gateway via node.hello. Preserve the desktop IPC candidate.

### Cycle 8 · 2026-12-27 · Desktop worker registration

- apps/desktop/src-tauri/src/shell.rs emits resource.worker-changed on local IPC. apps/web/src/hooks/useUICommands.ts:1146 triggers registerDevice, which sends node.hello with resource.worker and optional resource.worker.sharing. TypeScript ws.ts broadcasts node.updated. Rust ws.rs publishes that registration update. No gateway broadcast of the IPC event was found. Keep the candidate open and retain all 749 entries.
- TypeScript index.ts:1453 runs UtcpManager.connectAll for enabled manuals. The bridge checks the approved digest before registration. Rust registry audit redaction alone cannot establish that service. The matrix now identifies both boundaries. Matrix generation, --check, both matrix-map tests and HTTPS comparison passed at 747/749. Last native preflight still has 52 changed and 15 unmapped references. Contract inventory validation remains blocked separately.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_ws_messages -- desktop_worker_sharing paired_node_hello` failed to compile in `95355214-0a36-4762-873c-c1ef3b4ecf4b`. Concurrent edits supplied AcpModel.instructions. Corrected the stale _state_dir binding while keeping both settings and Linux guard state. `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_ws_messages --no-fail-fast -- stored_guard_accepts_only_the_saved_baseline desktop_worker_sharing paired_node_hello` is queued in `85b7ff3f-2b5f-491e-9cb8-01ac117068ef`.
- Next verify the sharing transition and guard baseline. Only attach passing evidence to the observed wire events. Do not count the desktop signal as a server broadcast.
- The combined run `85b7ff3f-2b5f-491e-9cb8-01ac117068ef` failed before tests. The repository generation initializer lacked instructions (E0063) and sub_agent called missing add_worker_tools (E0425). Verified current edits now provide instructions: None and use scoped_tools. Left those edits intact. Strict validation passed via cached OpenSpec in `85c5d0db-3a3b-44f3-a1c0-869beef9e655`. Retrying the same combined warm command in `69d362da-1693-48e3-9959-f4729fee626a`. No new mapping credit pending results.
- Next service review confirmed utcp-bridge.ts connectAll skips disabled configurations and connect unregisters old tools, discards superseded attempts and exposes no tools for a changed digest. A safe native path also needs owner-bound vault access, URL and resolved address checks, approval before registration and consent at invocation. Rust src/tools/registry.rs handles audit redaction only. Keep the service open. Last gate counts remain 15 unmapped and 52 changed, with a separate stale contract inventory failure.
- Combined warm rerun `69d362da-1693-48e3-9959-f4729fee626a` passed all three filters listed above. The saved guard baseline passed. The paired desktop toggled sharing off, on and off again while terminal permission stayed false. The paired-node replacement regression passed. Attached the new binary test only to node.hello and node.updated. The client literal scanner includes resource.worker-changed even though the desktop emits it locally. A gateway mapping remains blocked by the absence of a TypeScript wire event.
- `499851b6-224e-446b-b98b-a9b18daa24a3` passed strict OpenSpec validation, api-inventory.mjs --write and --check, matrix.mjs generation and --check, node --test on matrix-map.test.mjs and api-inventory-ws.test.mjs (24 passed), and HTTPS byte comparison. Still 747/749 and 317/538 verified sources. Native preflight has 52 changed and 15 unmapped sources. Contract coverage separately failed inventory validation. No fingerprints changed.
- Next implement a focused UTCP configuration intake step under OpenSpec. TypeScript utcp-server-tools.ts reads utcp-manuals.json, validates each entry independently and skips invalid entries. Keep the service unmapped until native connection, owner and vault isolation, address policy, digest review and consent have binary evidence.

### Cycle 9 · 2026-12-27 · Offline UTCP intake

- Reviewed utcp-server-tools.ts loadUtcpManualConfigs and normalizeCallTemplate, utcp-bridge.ts assertValidUtcpManualConfig and connectAll, and utcp-vault.ts credential and auth checks. Added a scoped startup diagnostic for owner-bound plain GET templates. Limit reads to 1 MiB. Treat duplicate IDs, credential templates and unsupported shapes conservatively. Only aggregate counts go to stderr. No secret resolution, discovery, registration or approval. Strict OpenSpec validation passed in `9da8a33e-6f09-4cbc-af75-fd70ce9e8fef`.
- Queued `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_intake utcp_audit_redacts binary_startup_requires` in `186a8f9e-42ac-47a6-b097-663c5e09dbee`. Verify results before marking tasks complete. Next regenerate and check the matrix. Still 747/749, with 15 unmapped sources and 52 changed references at last preflight. Contract coverage failed separately. Keep UTCP open pending transport, vault, digest and consent evidence.
- Run `186a8f9e-42ac-47a6-b097-663c5e09dbee` exited 101. Both unit tests and the absolute database path regression passed. The mixed binary fixture timed out awaiting utcp.offline. Host umask 0002 permits group writes, which the reader rejects. The TypeScript writer explicitly sets mode 0600. Matched that mode for mixed and malformed input and added a Unix 0660 case expecting utcp.invalid-config. Repeated the same warm command in `77b59f5b-e45a-49a5-b1e6-bb7b80126c82` without changing the reader.
- Next review digest compatibility with TypeScript utcp-bridge.ts lines 274–287. It sorts tool names and nested object keys with localeCompare, preserves array order and hashes JSON.stringify output. Verify shared fixtures including punctuation and mixed case before trusting a stored approval. Keep registration disabled during this review.
- Execution `372ea298-4d56-4741-ad8c-38b271636a73` passed api-inventory.mjs --write and --check, matrix.mjs generation and --check, node --test on matrix-map.test.mjs and api-inventory-ws.test.mjs (24 passed), and HTTPS byte comparison. Still 747/749 mappings and 317/538 verified live sources. 15 unmapped and 52 changed references remain. No new credit while the binary rerun is pending.
- Warm rerun 77b59f5b-e45a-49a5-b1e6-bb7b80126c82 exited 0. Both unit tests and both binary tests passed, including malformed and group-writable input, unchanged file contents, canary checks and no connection at the test listener. Completed OpenSpec 13. No service credit.

### Cycle 10 · 2026-12-27 · Offline UTCP review fixtures

- Reviewed packages/gateway/src/tools/utcp-bridge.ts digestUtcpTools, connect and invocation digest checks, plus utcp-server-tools.ts pending digest recheck before saving approval. TypeScript hashes the discovered tools, never just the configuration. Shared en-US fixtures cover punctuation, case, numeric property order, JS numbers, Unicode, arrays and an empty catalog. Generated from the actual bridge in d1dfcd87-8de3-43a5-91cf-12f041d1e7b2. OpenSpec validated in 935ad75c-a4ab-4383-be7d-30162efa4979.
- Nightly rustfmt unavailable, used stable for formatting the new module only. Warm verification bdc5f952-0c4e-4d6d-be5b-21248a0c3036 queued with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. The digest helper is test-only. Binary fixture checks that a stored digest neither leaks nor triggers a connection. Initial standalone Bun run failed on node:test outside its runner, switched to standalone strict assertions.
- Next verify both executions before completing tasks 14.1 and 14.2. Then review owner-specific manual lookup and TypeScript vault mapping boundaries before any discovery. Keep both mappings open. Last preflight found 15 unmapped and 52 changed sources. Contract coverage separately failed on stale inventory and claims.
- Follow-up contract review (7484f3a5-e8d5-408c-8703-e890382e8fc3) found that utcp-server-tools.ts rejects scheduler/workflow management and foreign or disabled manuals. Review requires explicit non-auto consent, a second connection with unchanged pending digest and an unchanged stored configuration under the write lock. Listing filters by user. Vault mappings require ASCII alphanumeric or underscore names and nonblank keys. Check missing placeholders without resolving values in the next offline step.
- e4e70062-4a2a-4481-8316-5740906f2a01 passed bun packages/gateway-rust/tooling/verify-utcp-digest.mjs (three en-US fixtures), strict OpenSpec validation, api-inventory.mjs --write and --check, matrix.mjs generation and --check, node --test matrix-map.test.mjs api-inventory-ws.test.mjs (24 passed) and live HTTPS byte comparison. Still 747/749 mappings and 317/538 verified sources. Await bdc5f952 before crediting Rust fixture parity.
- Admission blocker bdc5f952-0c4e-4d6d-be5b-21248a0c3036: shell exit 1, run-NlaLcA/run.json exit 75 after 900020 ms, empty validation.log. No tests started. 46c5bc74 and bcccc4ec identified release build holder PID 388827. 8d5e8006 confirmed turnover to 434409. Retry the same focused command through the queue, leaving other builds alone. OpenSpec 14 remains unchecked.
- 8d5e8006 confirmed TypeScript validates mappings on both the configured template and discovered tool templates after registration. Rust plain_get excludes nonempty mappings and URL substitutions. Next compare offline placeholder fixtures only after digest verification. No change to registration or ownership.
- Warm retry 4a95b175-5f52-4281-81de-dd6b5322249b (run-E5BfTA) queued. 59ebee43 reviewed utcp-vault.ts: scan values for $NAME and ${NAME}, check direct then manual-prefixed mappings with doubled manual underscores. The HTML embeds this log and was stale after adding the blocker. Regenerate and check with node packages/gateway-rust/tooling/matrix.mjs and its --check mode.
- Second admission blocker. terminal.execution reported 4a95b175-5f52-4281-81de-dd6b5322249b failed after 73.792 s with no exit code. 4a7381fc and 8d46d5c3 confirmed run-E5BfTA still says running but PIDs 439844 and 439854 are gone, validation.log is empty and utcp-digest-retry-1.log ends at queue admission. Observed the current queue holder 444964 and Cargo 444966 on a separate library run. No Rust test results, no second exit 75 inferred. Pause with OpenSpec 14 unchecked and both mappings open. On resume retry the Cycle 10 warm command after capacity returns and verify both targets before proceeding to vault mapping fixtures. Last gates remain blocked independently by 15 unmapped and 52 changed sources and by contract inventory drift.
- Resumed Cycle 10. 01985a96 and bf177258 confirmed other queue users and reviewed the TS canonicalizer and Rust fixtures. Repeated the Cycle 10 warm command in d6e37e75-84fa-4cbd-b6b6-8eb79f7f75e8 (run-6VYsL6). No credit pending Rust results. 5a5e92ec passed bun packages/gateway-rust/tooling/verify-utcp-digest.mjs (three fixtures). OpenSpec was absent from PATH. 84d86cc9-b849-4ff2-b788-c9c028d65dc0 passed cached openspec validate track-rust-gateway-progress --strict and node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs (24 passed). Next fixtures should cover utcpVariables ignoring strings containing $ref, rejecting depth over 32 and deduplicating by first occurrence. hasMapping checks direct then namespaced keys, while actual resolution prefers the effective key before stripping the prefix. Keep secret resolution disabled. Last preflight still has 15 unmapped and 52 changed references. Contract inventory is separately blocked.
- Verified warm retry d6e37e75-84fa-4cbd-b6b6-8eb79f7f75e8 against run-6VYsL6 (95fe884a). Same Cycle 10 command passed three library and two binary tests including the saved digest, unchanged file, redaction and idle listener. Fixture comparison only. No native approval or discovery credit. Next check missing template mappings offline. Still 15 unmapped sources, 52 changed references and separate contract inventory failures.

### Cycle 11 · 2026-12-27 · Missing vault mappings

- Reviewed utcp-vault.ts utcpVariables and hasMapping. Bun direct checks against missingUtcpVaultMappings passed for escaped prefixes, direct keys, repeated names, ignored reference strings and depth 32/33 (fbcda7e5). Rust now counts affected unsupported manuals once, checking only their own template values and mapping names. No secret resolution, key validity claim, registration or approval.
- Strict OpenSpec validation and node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs passed 24 tests (70611d48). Warm run-Y0PHmu, 1557f914-7fcc-4a05-a3b1-40e3468ae40e queued behind run-LLDnGJ with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Next verify the mapping boundaries and binary listener, file and redaction checks before checking off section 15. Both interfaces remain open. Last preflight flagged 15 unmapped sources and 52 changed references. Contract inventory remains separately blocked.
- Verified 1557f914-7fcc-4a05-a3b1-40e3468ae40e against run-Y0PHmu (3306670f). Four library and two binary tests passed including depth limits, mixed mappings, disabled-row isolation, unchanged configuration, redaction and idle listener. Next review the owner-bound startup configuration path. No mapping credit for diagnostics alone.

### Cycle 12 · 2026-12-27 · Owner and vault loader inputs

- Reviewed index.ts startup, loadUtcpManualConfigs, UtcpManager.openManual and JaitVaultVariableLoader (cf7ac0fb, 5af00e30, 417d9164). Startup uses the configured owner without prompting. Isolate invalid identifiers and vault key references before scanning, preserving stricter duplicate and blank-owner rejection. No changes to network, vault access or registration.
- Bun direct constructor checks (3feb2eaa) passed ten cases including ASCII names, owner requirement, Unicode category C and 128 UTF-16 units. Strict OpenSpec passed before edits (6beda87a) and again with 24 passing node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs regressions (ee0626c2).
- Warm run-vPDFd7 (e9729a52-c399-4e44-a44d-7f3b79f01a92) queued with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Verify mixed-row binary isolation before completing section 16. Next review discovery response validation and stale connection attempts against UtcpManager.connect (003f5c87). No mapping credit. Last native preflight found 15 unmapped sources and 52 changed references. Contract inventory and claims remain separately blocked.
- Verified e9729a52-c399-4e44-a44d-7f3b79f01a92 against run-vPDFd7 (0e58c2fb). Five library and two binary tests passed. Invalid owner, identifier and key rows stayed isolated alongside a valid candidate. Logs were redacted, configuration unchanged and listener idle. Matrix regeneration and check use node packages/gateway-rust/tooling/matrix.mjs with no arguments then --check.
- Matrix regenerated and checked (409f35a2), 747/749.

### Cycle 13 · 2026-12-27 · UTCP transport isolation

- Reviewed UtcpManager.openManual and connect (42146ccf). Registration requires validated definitions and an exact saved digest on the current attempt and config. Stale results are discarded. Offline intake cannot demonstrate this. Found that invalid protocols and nested unsupported auth could inflate missing-variable counts before discovery. Exclude these from that count while retaining unsupported totals.
- Bun direct assertValidUtcpManualConfig checks passed 25 cases (89fa2cca). Strict OpenSpec validation passed before and after edits. All 24 node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs tests passed (ee4fc785).
- Warm run-rjSUXl (cecd26f9-0eec-4a7c-8e41-bcdcb3aeb400) pending with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Next verify the mixed-template binary and library tests, then review native discovery with an injected offline response, including rejected schemas and stale attempts. Keep both mappings open. Last preflight flagged 15 unmapped sources and 52 changed references. Contract coverage remains independently blocked.
- Verified cecd26f9-0eec-4a7c-8e41-bcdcb3aeb400 against run-rjSUXl (b1bf3a70). Six library and two binary checks passed. Three manuals referencing absent variables produced one missing-mapping count after transport and auth filtering. The local listener remained idle and the file unchanged. Section 17 complete. Matrix regenerated and checked with node packages/gateway-rust/tooling/matrix.mjs and --check.
- Cycle 13 matrix check passed at 747/749 (f938ec73).

### Cycle 14 · 2026-12-27 · Offline discovery review

- Reviewed UtcpManager.connect, validateManual, registry cleanup and owner checks (f938ec73, 6d4a0743, 43f05d04). Added injected response tests for current, superseded and owner-replaced attempts, schema and size limits and digest comparison. The review module remains test-only until transport integration. Production intake now excludes persisted response fields from plain candidates. This is intentionally stricter than TypeScript. No registration or access grant.
- Strict OpenSpec passed before implementation (34eaa985) and after. Bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs and verify-utcp-digest.mjs passed, as did all 24 node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs tests (804bca19).
- Warm run-XOch74, 17f5db54-85f5-40f6-a08c-15b5b9e76083 pending with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Verify response tests and embedded-field isolation in the binary before completing section 18. Next integrate guarded transport against an injected loopback server only. Reviewed TS hostname and address checks and Rust voice adapter pinning (0d22ca6d). Preserve proxy bypass, redirect denial, limits, cancellation and offline startup. Both interfaces open. Last preflight reported 15 unmapped sources and 52 changed references. Contract coverage remains separately blocked.
- Recovery found no exit code for 17f5db54. The retained run-XOch74 log ends with compiler warnings and no test summary. Both recorded processes exited (cedb8f7d, 0cdd6f0d). Retried the same warm command once as run-LkCk6Y (258ec75c-15ae-4524-9aa5-ac08e1a03015). Section 18 awaits results.
- Rechecked the desktop emitter and web listener (5e8d16c1). Keep resource.worker-changed open. The TypeScript HTTP guard checks every address, pins the hostname, bypasses proxies and propagates aborts (b5dff2ba). For the next fixture use an explicit owner and loopback target, deny redirects, and enforce the byte cap while streaming. The offline review currently limits raw bytes, stricter than TypeScript's serialized character count.
- Native preflight via `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (4c12947c). The same 15 sources lack both inventory entries and mappings, with 52 changed references. Existing native-coverage.json path edits left untouched.
- Warm retry 258ec75c passed eight library tests and both binary tests (runner log checked in 258fd6fa). Late attempts and malformed replies were rejected. Four persisted response fields were isolated alongside a valid candidate and the listener stayed idle. Section 18 complete.
- Separate `node tests/contract/run.mjs coverage` failure (021f46ef, counts checked in 5bea0860) reported 1,043 verified declarations, 3,558 pending requirements, 142 changed sources, 28 unmapped files, 41 invalid parity and 108 invalid source parity diagnostics. These counts overlap. No claims refreshed. Matrix regenerated and checked with `node packages/gateway-rust/tooling/matrix.mjs` then `--check`. Next test owner-bound local transport with an injected listener only.

### Cycle 15 · 2026-12-27 · Local discovery transport fixture

- Cycle 14 matrix check passed at 747/749 (8577a8ee). All 108 invalid source parity messages reference missing files (90e3dcf9). Restore or repeat those reviews before claiming coverage. Native preflight still has 15 missing sources and 52 changed references. Contract coverage remains independently blocked.
- Strict OpenSpec passed before implementation (80c9cb18). Mirrored the TypeScript address checks for a restricted test-only path (b5dff2ba). Only a matching loopback socket can serve the request. The fixture pins localhost, disables proxies, denies redirects, caps streamed bytes and tests cancellation before dispatch. Added a binary case for saved approval on localhost. No production transport, credentials or registration.
- Pending warm `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires` (a8ccc85a-b7ec-42de-90be-992c03693956). Post-edit strict validation, Bun discovery and digest checks and inventory regressions submitted as 46b121a5. Verify both before checking section 19. Next compare the bridge's real manual format and owner-bound registration with the fixture before considering production integration. Keep both mappings open.
- Post-edit checks passed (46b121a5). Ran `openspec validate track-rust-gateway-progress --strict`, Bun on `packages/gateway-rust/tooling/verify-utcp-discovery.mjs` and `verify-utcp-digest.mjs`, and `node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs` (24 passed). Rust results still pending.
- Reviewed the authenticated OpenAPI fixture (1454076e) and bridge (295bb03e). The injected Rust response expects a normalized tools array. TypeScript first converts the document, scrubs secrets and normalizes auth before comparing the digest. Next capture that normalized descriptor with synthetic credentials and verify owner isolation and redaction offline. Registration must reject name collisions before any mutation and retain external high-risk tools with dangerous consent. No mapping credit for the transport fixture.
- Matrix regeneration and check passed at 747/749 (4eb33745). Recovery of a8ccc85a found no exit code. run-gCwJSA stopped at compiler warnings without test results (63a52c31, 6ac4cc4e). The runner, Cargo and compiler lock holder had exited (846e836d). Retried the same warm command once as run-Z6wx09 (1932a459-d042-4bed-a01f-ed596b8cd30d). Both section 19 tasks remain unchecked pending results.
- Compared utcp-bridge.ts and its authenticated header test against discovery.rs (ae57a4b2). Before digesting, TypeScript removes sensitive header names case-insensitively from header_fields, properties and required, rejecting them without auth. Rust still checks only plain templates. Next synthetic fixture should preserve harmless headers, reject missing auth and verify that changing a synthetic secret leaves the placeholder digest stable. Use the configured owner for startup lookup and no prompt. Keep production offline.
- Warm retry 1932a459 passed ten library and two binary tests (run-Z6wx09 checked in 7c407853). Section 19 complete. The test listener verified endpoint pinning, redirect denial, limits and cancellation. The binary stayed offline with localhost approval. Matrix regenerated and checked after the previous log edit (12088887).

### Cycle 16 · 2026-12-27 · Default API-key header comparison

- Cycle 15 matrix regenerated and checked at 747/749 (97dba3b6). Strict OpenSpec passed before implementation (e3e3a4a7). Reviewed shorthand, loader and bridge behavior (07314ba9, b451ad96, 71c15806). Injected two synthetic values into the TypeScript bridge (4531a3f9). Both owner-scoped reads produced the same pending digest with no exposed tools or value in the result.
- Added a shared post-conversion descriptor and test-only Rust comparison for the default header and X-Region. Only the description receives a synthetic value. The binary case exercises mapped authenticated startup with a saved digest. No production transport, credentials or registration. The desktop still emits resource.worker-changed locally (71c15806). Keep both mappings open.
- Pending warm run-wzuFJ7 (8b33779a-c5d7-477c-983e-3a473e36ce73) with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Submitted `bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` (080ef113). Verify both before checking section 20. Next compare tool name collisions and approval changes with the TypeScript registry before implementing any registration. Last native preflight reported 15 missing sources and 52 changed references. Contract coverage separately reported stale inventory and invalid claims including 108 missing review files or references. No fingerprints changed here.
- Both Bun checks, all 24 regressions and strict OpenSpec passed (080ef113). Rust compilation stopped before tests with E0506 (8b33779a, verified in ff77b4a8). The negative cases reused a borrowed configuration. Gave each case its own binding, typed the closure arguments and required a present expected digest. Submitted the same warm command as run-0WeVua (13440bdc-5862-48d1-b76e-fb2961b2b184). Section 20 awaits both Rust test targets.
- Reviewed registerUtcpTools and callTool against the Rust registry (cee72385). An offline Bun probe (f4b09e8e) confirmed that ping and fixture.ping collide after prefix removal, and an occupied second name prevents even the first insertion. The valid wrapper retained owner, external tier, high risk and dangerous consent. Rust register replaces entries, including compatibility tools. Check the entire batch with has before mutation. On changed definitions TypeScript removes tools and requires fresh review. Keep invocation disabled until those checks and owner isolation are verified.
- Warm rerun 13440bdc passed 11 library and two binary tests (run-0WeVua verified in 8b94cac5). Section 20 complete. Rust matched the TypeScript placeholder digest and rejected wrong owners or absent auth or mappings. The binary kept mapped authentication unsupported without logging the mapping or contacting the listener. Matrix regeneration and check passed at 747/749 (7062063c).

### Cycle 17 · 2026-12-27 · UTCP batch collisions

- Cycle 16 matrix regeneration and check passed at 747/749 (bf1f0165). Corrected a missed spec path and verified the scenarios with strict OpenSpec before implementation (f080cf74). Checked the current TypeScript wrapper, approval and registry contracts (8b94cac5, a1c7f493, 0a20776f). Generated the shared collision digest with the TypeScript bridge (0e797cdc).
- Added an isolated batch check using the native ToolRegistry and inert handlers. Test owner, attempt and digest checks, collisions within the batch and with canonical or compatibility entries, and the successful wrapper's consent metadata. Exercise a persisted batch with its matching digest in the binary. Production startup remains offline. Both interfaces stay open. Last native preflight reported 15 unmapped sources and 52 changed references. Separate contract coverage remains blocked by stale inventory and invalid claims.
- Pending warm run-3WEupU (94087bcb-8774-44b0-8c40-c439800c8742) with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires`. Submitted `bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` (6dfe51d5). Formatting and scoped whitespace checks passed (0528166d).
- Next test revocation on reconnect, manual removal and changed definitions. The bridge checks context ownership and MCP settings access before reconnect and clears the manual prefix before opening the client (0528166d). Preserve unrelated registry entries by tracking the specific tools installed by the manual. Never remove a replacement by name alone.
- Verified warm log run-3WEupU (580611f2) and execution 94087bcb. All 12 library and two binary tests passed, including collision rejection and offline startup. Both Bun scripts, 24 regressions and strict validation passed (6dfe51d5). Matrix generation and check passed (2d31f74f) at 747/749. Section 21 complete.

### Cycle 18 · 2026-12-27 · Scoped manual cleanup

- Strict OpenSpec passed before implementation (1ac3db75). Compared the bridge and registry (580611f2, 17db4058, 2682c2a3). TypeScript clears a prefix before opening the client. Rust's isolated registry checks the original registration handle, so same-name replacements and unrelated tools survive. Removal invalidates the slot. The TypeScript removal tool checks both current and persisted ownership before deleting the configuration (6f490a87). The Rust test exercises in-memory cleanup only.
- Scoped whitespace and rustfmt checks passed (462fed14). Submitted the same warm command as cycle 17 (3a8f517c, run-KxE0VG) and both Bun scripts, inventory and matrix tests and strict validation (296960b0). See follow-up for results.
- Source review (7800d0c9) confirms Rust startup only calls inspect, while TypeScript passes saved manuals to connectAll. Next connect the isolated discovery tests to the actual startup selection code, including duplicate IDs, disabled rows and owner isolation. Never authorize a connection from aggregate counts. No production transport or execution enabled. Keep the desktop-only resource.worker-changed candidate and UTCP service open. Native preflight last found 15 unmapped sources and 52 changed references. Contract coverage separately reported stale inventory and invalid claims.
- Both Bun scripts confirmed the TypeScript owner and settings checks, immediate removal on reconnect, changed digest review and late result rejection. All 24 regressions and strict OpenSpec passed (296960b0). `node packages/gateway-rust/tooling/matrix.mjs` and `--check` passed (0ac4f535) at 747/749. Section 22 awaits Rust verification.
- Verified run-KxE0VG (3a8f517c, log acb81ea2). All 13 library and two binary checks passed including scoped revocation and offline startup. Section 22 complete.

### Cycle 19 · 2026-12-27 · Startup manual selection

- Reviewed TypeScript addManual and connectAll (acb81ea2, f30d8c2b) and configuration checks (4a7c5153). Strict OpenSpec passed before implementation (7da71828). TypeScript retains the last configuration with a given ID, then skips disabled entries. Rust excludes duplicates even if disabled or owned by another user. Startup now retains borrowed candidates for isolated discovery and derives the aggregate from them. Added order and owner tests plus a binary case with an independent valid manual. Production still stays offline.
- rustfmt caught a duplicated edit in the diagnostic match (f4c62320) before Cargo ran. Corrected the match, checked formatting and submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires` (85ec85a2). Scoped whitespace checks passed (522343d3).
- `bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict && node packages/gateway-rust/tooling/matrix.mjs && node packages/gateway-rust/tooling/matrix.mjs --check` passed (ee7b77be). Both orderings confirmed, three digest fixtures, 24 regressions, strict validation, matrix generation and check at 747/749.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (ac6152c9). 15 missing mappings also lack inventory entries. 52 changed references need review (522343d3). Desktop shell still emits resource.worker-changed locally and the web listener registers the device. Do not invent a gateway sender. Keep both mappings open.
- Verified run-3FuXr4 (85ec85a2, 4b38d219). All 14 library and two binary tests passed including startup selection. Section 23 complete. Next compare a plain OpenAPI GET against the actual TypeScript client.

### Cycle 20 · 2026-12-27 · Isolated OpenAPI GET review

- Reviewed the bridge and SDK conversion (1dc35297, acd9068a, 25c68aa3). The installed HTTP converter derives the template name from the title, then the SDK prefixes the operation with the configured manual name. The actual TypeScript client confirmed the digest through a loopback server (95ca7c4c). Strict OpenSpec passed before implementation (5e04e675).
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (69735f75). Both requests fetched the document. No invocation or registration in Jait. Changing the description produced a different pending digest. Rust checks both digests, rejects extra fields and unsafe origins, and uses the existing bounded local stream. This test-only subset excludes authenticated documents, parameters and multiple paths. Production remains offline. Both interface gaps stay open.
- Scoped whitespace and rustfmt checks passed (e52387be). Submitted warm run-VIXmsH (760675ee) using the cycle 19 command and the same two Bun regression scripts, inventory and matrix tests, strict validation and matrix generation/check (4f6f6126). Last native preflight failed on 15 unmapped and 52 changed sources (ac6152c9). Contract coverage ran separately (c1dd6755).
- Next ensure a reviewed conversion and the isolated registration path consume the same validated descriptor batch. Today install_handles reparses a raw tools array and therefore cannot register OpenAPI. Keep inert handlers and the current owner, attempt, approval and collision checks.
- Separate cycle 19 `node tests/contract/run.mjs coverage` failed (c1dd6755, counted in bd5afe37). The audit reported 1,043 verified declarations, 3,558 pending requirements, 142 changed sources, 28 unmapped files, 41 invalid parity claims and 108 invalid source parity diagnostics. Categories overlap. The missing mappings include utcp-bridge.ts, its test, utcp-server-tools.ts and utcp-vault.ts. No inventory entries, fingerprints or claims changed.
- Verified 760675ee (run-VIXmsH) and 4f6f6126. All 15 library tests, both binary tests, both Bun scripts, 24 regressions and strict validation passed. Generated and checked 747/749 mappings with 52 changed references. Section 24 complete.

### Cycle 21 · 2026-12-27 · Registration from approved descriptors

- Strict OpenSpec validation passed before implementation (31abadcf). Reviewed TypeScript open, connect, naming and collision checks (35b31cd9, 1bf5741a, 9b9d03e0). The loader requires matching manual and template names in this Rust subset. The isolated registry now consumes the descriptors used for digest approval, including the converted GET. No live registration, networking or vault access added.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (d5f4327c). The real TypeScript client fetched the loopback document three times. The test registry stayed empty before approval, received utcp.fixture.ping with dangerous consent and the expected owner, then lost the tool on changed discovery.
- Nightly rustfmt unavailable (3b9e9d99). Used installed rustfmt, scoped whitespace check and the cycle 19 nightly warm test command (5d7e65a0). Rust results pending. Both Bun regressions, inventory and matrix regression suite, strict validation, matrix generation and check passed with the cycle 19 command (cf79f3e1). Still 747/749 and 52 changed references. Native preflight remains blocked (ac6152c9), separately from contract coverage (c1dd6755).
- Rechecked the Windows desktop event and web listener (427fdf22, a8425ace, 9b9d03e0). No gateway sender found. Keep the candidate. Next verify owner-scoped vault lookup against the TypeScript loader with synthetic data, including absent credentials and no startup prompt. Binary startup remains offline.
- Next test boundary (7418cd18, 8547fd84). TypeScript prioritizes the effective variable key, reads the owner's api-key and cannot prompt without interactive context. Rust get_value distinguishes Some(owner) from global None. Use an isolated database to check missing owner values never fall back to another user or global credentials. Existing shorthand tests supply a synthetic value directly.

- Verified 5d7e65a0. All 16 library and two binary checks passed including approved GET registration and offline startup. Section 25 complete.

### Cycle 22 · 2026-12-27 · Owner-only startup variables

- Reviewed TypeScript namespace escaping, mapping precedence and noninteractive lookup (05336c9a, d65cafda) and the existing Rust vault API and database fixtures (2f12f890). Strict OpenSpec validation passed before editing (17bb499b).
- Added an isolated resolver using the existing secret service with an explicit owner and api-key type. Its in-memory database fixture includes a global row, another user, a different type and a valid short mapping. The owner's exact value feeds shorthand review. No production vault reads or network connections.
- `bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (6d88ffcc). The actual TypeScript loader rejected a missing exact key despite a usable short key and made no prompt. Formatting and scoped whitespace checks preceded the cycle 19 nightly warm command (4de28507). Rust verification pending.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` followed by the cycle 19 Bun, Node, strict OpenSpec and matrix commands passed (e3ebfec6). All 24 regressions passed. Generation and check agree on 747/749 mappings and 52 changed references. Native preflight remains blocked on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage separately failed on source inventory and parity evidence (c1dd6755).
- Binary startup only runs inspect (e4d38589, 0fbf43a7). The real TypeScript loader validates stored configuration before connectAll (68beaa0e, b11ccb8e). Next compare the stored configuration path to Rust startup selection using the same TypeScript-written manual and a focused binary fixture. Keep the desktop candidate and UTCP service open.

- Verified 4de28507. All 17 library and two binary checks passed including owner-only vault resolution and offline startup. Section 26 complete.

### Cycle 23 · 2026-12-27 · Stored credential rejection

- Reviewed current edits and TypeScript storage, credential rejection and field classification (b9191aa4, 36117a61, 0d3995e7, efa43951). Strict OpenSpec validation passed before implementation (b6094d46).
- `python3 scripts/artifact-retention.py --run utcp-storage -- bun packages/gateway-rust/tooling/verify-utcp-storage.mjs` passed (c08cb19e). The TypeScript writer reproduced the synthetic fixture byte for byte with mode 0600. The loader skipped the literal header row and found one missing mapping. Rust now shares audit field classification and rejects literal credentials before counting missing mappings. The binary fixture changes only the listener port and checks zero connections, no configuration disclosure and unchanged storage.
- Scoped whitespace and formatter review (0e003aef). Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake utcp_audit_redacts binary_startup_requires` (c251409d). Results pending.
- Storage comparison followed by the cycle 22 OpenAPI, Bun, Node, strict OpenSpec and matrix commands passed (09e79b03). All 24 regressions passed. Generation and check agree on 747/749. Native preflight last failed on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage failed separately on stale inventory and invalid claims (c1dd6755). No coverage updates.
- Reviewed the desktop listener, inventory and existing paired-node test (b6add83c, 0b84dd45, 98f2ca43). Next check that the binary never forwards the desktop-only worker notification during the tested node.hello → node.updated sequence. The current test skips unrelated frames. Keep the candidate in the matrix without credit for a gateway sender. Production UTCP startup remains offline.
- Warm runner completed successfully (c251409d). All 18 library and both binary tests passed, including stored credentials and offline startup.

### Cycle 24 · 2026-12-27 · Desktop event isolation

- Reviewed desktop and gateway senders (0e25bed3). Strict OpenSpec validation passed with the offline package (cabd0523) after the unqualified CLI failed to resolve.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_ws_messages -- desktop_worker_sharing_refresh_preserves_terminal_denial` passed (e7559959). Neither socket received the desktop notification during the bounded observation. All three updates preserved terminal denial. Keep resource.worker-changed as a candidate because TypeScript has no gateway sender.
- `node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && node packages/gateway-rust/tooling/matrix.mjs && node packages/gateway-rust/tooling/matrix.mjs --check` passed (72824e30). All 24 tests passed and 747/749 remain mapped. Native preflight still has 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage separately failed on stale inventory and invalid claims (c1dd6755).
- Next compare wrapUtcpTool with isolated Rust registration (67869d18, 68d32937). Keep production discovery offline.

### Cycle 25 · 2026-12-27 · Approved tool definitions

- Refreshed the cycle 24 matrix after logging (dfabf9fd). Reviewed current edits, parametersFromUtcp, wrapUtcpTool, schema defaults and registry normalization (64cdb5f2, edec597d). Strict offline OpenSpec validation passed before editing (5985dea7).
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (c0faec47). Compared the complete TypeScript definition excluding the execute function against a shared fixture. Three local document reads verified approval, registration and removal after drift. No tool invocation.
- Added matching metadata to isolated registration, a shared definition assertion and a schema and tags regression. Nightly rustfmt was unavailable (c9cdf4e4). The installed formatter and scoped whitespace check succeeded before the cycle 23 warm runner command (b559fe15). Rust results pending. Submitted the cycle 22 Bun, Node and strict OpenSpec checks (c9de99e8).
- Last native preflight failed on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage failed separately on stale inventory and invalid claims (c1dd6755). Production startup still only inspects configuration. Next check call-time owner and digest revalidation against TypeScript callTool (03d97494) with an inert transport. Preserve both open mappings.
- First warm run (b559fe15) passed both binary tests and 18 library tests. The remaining assertion compared a registered tool with the wrapper output. Both registries assign the settings page (5cfedf84, 8e353311). The same TypeScript OpenAPI command now checks both complete definitions and passed. Rust now checks both stages independently. Submitted the cycle 23 warm command again (bf6e72b2). Both Bun checks, 24 regressions and strict OpenSpec passed (c9de99e8).
- Reviewed assertOwner and callTool (d6c6a12a). MCP callers require settings access as well as a matching user. Before call-time work, close the earlier discovery gap (9f05d236, 5a52f61a, 33fcda34). TypeScript excludes UTCP from deferred model selection. Rust currently filters only the core tier. Keep production startup offline and test with an inert registration and a non-UTCP control.
- Corrected warm run bf6e72b2 passed all 19 library and both binary checks, including the complete definitions before and after registration.

### Cycle 26 · 2026-12-27 · Deferred model selection

- Verified existing Rust edits and TypeScript selectForLLM (72f5758a), its agent-loop caller and integration test (7a8632ff, 68399939). Cycle 25 matrix generation and check passed at 747/749, followed by strict OpenSpec validation (e53a364d).
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (12b8efa0). Direct search found the approved fixture. Automatic selection returned only the external MCP control. Disabling it left no results. Rust now filters UTCP by source before ranking. No Rust runtime caller of select_for_llm was found, so this is a registry change only.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires` (bd807d81) and the cycle 22 Bun, Node and strict OpenSpec commands (502505aa). Results pending. Binary checks cover offline startup only.
- Next compare owner visibility in MCP discovery (a190320f, f25b5681, 843a9e29). Rust list and search receive only a boolean indicating MCP origin. Keep anonymous access closed and verify the authenticated identity source before passing user IDs. Include binary_tool_policy tool_discovery_respects_visibility_over_http_and_mcp. Native preflight remains blocked on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage separately failed on stale inventory and invalid claims (c1dd6755).
- Warm run bd807d81 passed 20 library tests and both startup binary tests. Both Bun checks, 24 regressions and strict OpenSpec passed (502505aa). Matrix generation and check passed at 747/749 (53e031fb).
- After logging, matrix generation and check passed at 747/749 (a47666f1).

### Cycle 27 · 2026-12-27 · Owner visibility in registered list and search

- Reviewed TypeScript registry and meta-tools, Rust execution authority and the independent static MCP descriptors (3ad8079a, 8dc74539, 1701b569). Strict offline OpenSpec passed before implementation (87a09c1c).
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (7647e516). The real TypeScript list and search use caller identity even when input claims the owner. Checked owner, other, missing and empty ID with and without disabling the tool, plus missing metadata in both origins. Rust now uses the execution user before ranking and keeps anonymous MCP discovery closed. No registration at production startup or consent change.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp` (cec6b239) and the cycle 22 Bun, Node and strict OpenSpec commands (944365e6). Results pending. The binary checks cover startup and existing visibility rules. UTCP registrations are isolated library fixtures.
- Next address NativeCatalog separately. TypeScript filters registered tools by owner before account and handoff scope. Rust currently lacks the identity (f5eca791). Include jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp. Native preflight remains blocked on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage failed separately on stale inventory and invalid claims (c1dd6755). Keep both open entries and all fingerprints.
- Warm run cec6b239 passed all 21 library tests, both startup tests and HTTP/MCP discovery. Both Bun checks, 24 regressions and strict OpenSpec passed (944365e6). Matrix generated and verified at 747/749 (7d644ae0).
- Regenerated and checked at 747/749 after recording results (88243c65).

### Cycle 28 · 2026-12-27 · Catalog owner visibility

- Compared catalog-tools.ts against NativeCatalog, its only runtime constructor and existing changes (5fd9e67b, 0d8ae0aa). Strict OpenSpec passed before editing (88243c65). The native catalog now uses the authenticated execution user before calculating totals or ranking. Disabled and handoff filters still apply.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs` passed (1a9ece0f) for 48 combinations of origin, user, disabled state and handoff scope. Checked settings page counts and names, query matches and complete response data for leaked names. No tool invocation. `bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` passed (573bcb2b), including 24 regressions.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp` (3da33530). Rust verification pending. Binary tests exercise existing mounted tools and offline startup. Only library tests use isolated UTCP registrations.
- Next compare callTool preconditions using inert fixtures. TypeScript rejects disabled, foreign, unauthenticated MCP settings, unapproved and reconnecting calls before opening a manual (41591165). Rust has a separate verified settings context (f9549912). Keep discovery separate from authorization. Production inspection remains offline (2f130bf5). No coverage credit. Last native preflight failed on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage failed separately on stale inventory and invalid claims (c1dd6755).
- Warm run 3da33530 passed 22 library and four binary tests. Matrix generated and checked at 747/749 (67f7ff0d).

### Cycle 29 · 2026-12-27 · UTCP checks before opening a manual

- Matrix regeneration and check passed at 747/749 and strict OpenSpec passed before implementation (c218151f). Compared UtcpManager.callTool and openManual with the isolated discovery slot (6d01db67, 10e9c920, d160915f). The caller comes from context alone. Matching an owner does not grant MCP settings access or consent.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (c093e2c5). Nine rejections with forged input made zero additional client opens. Two authorized controls stopped at the injected factory. Rust uses the same cases with a callback restricted to review. Production still inspects offline. No mapping or fingerprint change.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp` (eeeef6ed) and `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` (7f434602). Verify both before closing section 33.
- Next compare a changed manual during call-time review and digest mismatch against the real manager. Check revocation by registration identity (41807647) without invoking a tool. Native preflight last failed on 15 unmapped sources and 52 changed references (ac6152c9). Contract coverage separately failed on stale inventory and invalid claims (c1dd6755).
- Recovered eeeef6ed passed 23 library and four binary tests. 7f434602 passed 24 regressions and strict validation. node packages/gateway-rust/tooling/matrix.mjs and --check passed at 747/749 (c3d2dd19).

### Cycle 30 · 2026-12-27 · Changed UTCP definitions during a call

- Compared UtcpManager.callTool with Discovery and OfflineManual (ae87aa9d, c3d2dd19). Strict OpenSpec passed before implementation (cdcc949a). `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (cbded8fa) after fixing duplicate fixture names. A late response after value-equal replacement preserved the current connection. A current mismatch cleared registrations and recorded the pending digest in TypeScript.
- Isolated Rust review checks configuration identity and reconnect state before validating the response. A changed digest revokes only matching handles. The harness returns NeedsReview without persisting a pending connection. Production startup remains offline. No mapping or fingerprint change.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` passed (b742c49a), including 24 regressions. `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp` passed 23 library and four binary tests (2daa75b3). Split the two revocation cases to retain independent removal coverage and submitted the same command (49577108).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (61333865). The ledger has 523 entries for 538 live sources with 15 missing and 52 changed references. The desktop event remains local to IPC (a50a971c). No gateway broadcast or service coverage claimed.
- Warm rerun 49577108 passed 24 library and four binary tests. The new review check is library-only. The binaries exercise offline startup, visibility and catalog behavior. Matrix generation and check passed at 747/749 (eab4da91).
- `node tests/contract/run.mjs coverage` failed separately. The output filter ended with a broken pipe (81eb9eff). The complete coverage-audit.json written at 10:23 UTC (8413cd2d) records 319 issues including 142 changed sources, 28 unmapped files and 41 invalid claims. Some required review artifacts are missing.
- Next compare pending digest and explicit consent in utcp-server-tools.ts (b5c2fa62). Reject automatic approval, abort and changed definitions before saving. Keep the desktop candidate open per design and keep production discovery offline.

### Cycle 31 · 2026-12-27 · Explicit approval of pending UTCP definitions

- Reviewed createUtcpReviewToolsTool, ConsentDecision and existing edits (c679b510, 7bd1cc9a, 4cc6fd45). Strict OpenSpec passed before implementation (48715418). The isolated Rust review checks owner and explicit click or voice consent, recomputes the digest on reload and stops at storage review. No execution, configuration writes or production activation.
- `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (49b64a04). The actual TypeScript tool received injected definitions. Six cases cover denial, automatic approval, cancellation at consent or reload, changed definitions and an unchanged control stopped before file access. Checked preview, risk, policy, consent session and load counts.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (122d5257) and `timeout 15s bun packages/gateway-rust/tooling/verify-utcp-openapi.mjs && bun packages/gateway-rust/tooling/verify-utcp-digest.mjs && node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs && OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict` (c7bf88cc). Binary coverage checks offline startup, visibility and authority after consent separately from isolated UTCP review.
- Next compare configuration identity and serialized stored entries before saving (f03a42d7). Retain scoped reads, duplicate rejection and owner checks. Native preflight remains blocked on 15 missing and 52 changed references. Contract coverage separately reported 142 changed sources, 28 unmapped files and 41 invalid claims. No evidence or fingerprint credit added.
- Verified 122d5257 (25 library and five binary tests), c7bf88cc (24 regressions and strict validation), and matrix generation and --check (d8dbe12b, 747/749).

### Cycle 32 · 2026-12-27 · Protect the approval snapshot

- Strict OpenSpec passed (f90cd3a2). Compared utcp-server-tools.ts with the isolated review. The candidate binds the digest to the original object, compares ordered serialized entries, checks cancellation and preserves other owners. Rust additionally rejects duplicate matching IDs. No production writes, activation or fingerprint changes. Ordered fixture comparisons do not establish equivalence for every JS number or property order.
- `python3 scripts/artifact-retention.py --run utcp-review -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs --storage` passed (1cd02537), including six storage cases and six consent cases. Only the unchanged case wrote the digest in disposable storage. Stable rustfmt succeeded after nightly lacked the formatter. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (da7a83a7). Binary tests cover related startup and permission behavior, not the isolated candidate.
- `node --test packages/gateway-rust/tooling/{matrix-map,api-inventory-ws}.test.mjs` stopped at a changed client request count (97d074e9, a8aa700d). Reviewed all three useProjects sites (f8057a2b, cea982f9, a8444c1e, 8f663a99). Creation still uses the two session collections. Title generation now builds the POST and fallback PATCH from the session URL. Updated the exact count and rationale only. Rust handles fallbackName, while no matching TypeScript gateway field was found. No parity credit.
- Prior native preflight reported 15 missing and 52 changed references. Contract coverage separately reported 142 changed sources, 28 unmapped files and 41 invalid claims. Next compare post-save reconnect failure and newly pending definitions before any activation claim.
- Warm run da7a83a7 passed 25 library and five binary tests. All 24 regressions passed (5c40ab10). Matrix generation and check passed (7ccdd12a). Inventory --check failed (3d011a49). The computed title URL hid a client path. Bound the exact expression to the reviewed endpoint (ce39ebbe, 620b1f17), then ran `node packages/gateway-rust/tooling/api-inventory.mjs --write` (21a5510a). Diff 8a397ce6 retained all 294 paths. Only request counts, that review entry and a UTCP keyword hint changed. The service remains missing.
- `node packages/gateway-rust/tooling/api-inventory.mjs --check`, `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs` (31 passed) and `node packages/gateway-rust/tooling/matrix.mjs && node packages/gateway-rust/tooling/matrix.mjs --check` passed (9f04d7be, 747/749).

### Cycle 33 · 2026-12-27 · Reconnect after approval

- Reviewed utcp-server-tools.ts and UtcpManager.connect (ce39ebbe, da52722b, 084ded11). Strict OpenSpec passed (f6c5cffb). `python3 scripts/artifact-retention.py --run utcp-review -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs --storage` passed eight storage and reconnect cases (ede666e0). Failed and pending connections preserve approval on disk in the disposable fixture. Only the matching connection reports a tool count.
- Offline Rust review checks the saved snapshot and owner before a new attempt. A failed load or changed digest prevents success. This exercise counts matching descriptors without installing handles or claiming startup coverage. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (516e0774) and `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs`, inventory --check and matrix generation and check (37ed11a2).
- Last native preflight recorded 15 missing and 52 changed references. Separate contract coverage recorded 142 changed sources, 28 unmapped files and 41 invalid claims. No fingerprint refresh. Next integrate approval with the existing isolated batch registration and verify that a collision cannot report a successful reconnect (8a27cc11). Keep production offline.
- Warm run 516e0774 passed 25 library and five binary tests. Run 37ed11a2 passed 31 regressions, inventory verification, matrix regeneration and check at 747/749.

### Cycle 34 · 2026-12-27 · Registration after approval

- Strict OpenSpec passed (2696058a). Reviewed UtcpManager.connect and registerUtcpTools (904cacb4). TypeScript removes the manual prefix before loading. The fixture inserts an incumbent during loading, then checks that the real manager rejects registration, preserves the incumbent and leaves the saved approval intact. The clean control registers one tool. `python3 scripts/artifact-retention.py --run utcp-review -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs --storage` passed all nine storage cases (3ec733d3).
- The isolated Rust reconnect now requires successful batch installation in an inert registry before returning a count. No production activation. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (2f8af788) and `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs`, api-inventory.mjs --check, matrix.mjs and matrix.mjs --check (539093bb). Binary checks exercise startup and policy only.
- Last native preflight had 15 missing and 52 changed references. Contract coverage separately had 142 changed sources, 28 unmapped files and 41 invalid claims. No fingerprints changed. Keep the desktop IPC candidate open. Next retain installed handles in OfflineManual for owner-scoped removal after approval, preserving unrelated replacements (6aa16ccc).
- Warm run 2f8af788 passed 25 library and five binary tests. Run 539093bb passed all 31 regressions, inventory verification, matrix generation and check at 747/749.

### Cycle 35 · 2026-12-27 · Approved registration lifetime

- Reviewed TypeScript removal (c2d234a5, b7a64c1a, b04bf00d). The management tool checks caller and stored ownership, then the manager clears by prefix. Strict OpenSpec passed (1994c2d7). `python3 scripts/artifact-retention.py --run utcp-review -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs --storage` passed (ee1dc67d). With management rights held constant the wrong user could not remove the approved manual. Owner removal cleared the registration and connection, preserving the other stored entry.
- Rust now retains inert handles after approval. Explicit removal and disposal check registration identity to protect replacements. This intentionally differs from prefix cleanup. No production writes, connections or activation. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (535eb3a4) and `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs`, api-inventory.mjs --check, matrix.mjs and matrix.mjs --check (64791554). Binary tests cover startup and policy, not activation.
- Last native preflight reported 15 missing and 52 changed references. Separately contract coverage reported 142 changed sources, 28 unmapped files and 41 invalid claims. No fingerprint refresh. Next implement owner-filtered utcp.list_manuals for offline status through the native tool path (9d17589a, 180c3c14). Review disabled configurations separately from startup selection and never return vault values or templates.
- Warm run 535eb3a4 and regression run 64791554 exited successfully. All 31 regressions, inventory verification, matrix generation and check passed at 747/749.

### Cycle 36 · 2026-12-27 · Read-only manual listing

- TypeScript loader, disconnected status, owner checks and invocation paths reviewed in 62d24810, 8066c7ca, 792147d2 and a1af99aa. Strict OpenSpec passed (08b0bf85). `python3 scripts/artifact-retention.py --run utcp-list -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-storage.mjs` passed (d07545ce). The shared fixture includes another owner and a disabled manual with a vault mapping. The real TypeScript list tool rejected anonymous access and ignored spoofed IDs.
- The interactive Rust tool reads bounded state on demand, unlike TypeScript’s in-memory manager. It lists only validated plain templates with unique IDs. It reports disconnected status and exposes variable names only. No connection or credential lookup. MCP discovery is not added here. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_digest utcp_intake tools::registry:: binary_startup_requires tool_discovery_respects_visibility_over_http_and_mcp jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp project_authority_is_rechecked_after_tool_consent` (ac79ebe4) including the direct authenticated HTTP test. Submitted `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs`, api-inventory.mjs --check, matrix.mjs and matrix.mjs --check (b9118523).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (5ed043f4). The live inventory has 538 sources versus 523 recorded. All 15 missing sources lack native mappings, and 52 references changed. Separately submitted `node tests/contract/run.mjs coverage` (97c7b620). No fingerprints refreshed. Next check authenticated discovery and account restrictions before adding any MCP exposure. Keep both mappings open.
- Run b9118523 passed 31 regressions, inventory verification, matrix generation and check at 747/749. The focused Rust and separate contract results are pending.
- MCP review (6ab90e9a, 972236d3, dbd4585f, dfb6086c, 87f7e66a). A disposable Bun probe against ToolRegistry, createUtcpListManualsTool, listAdvertisedMcpTools and resolveMcpTool passed all six combinations of enabled/disabled and all/core/deferred plus dotted and encoded resolution (d6273797). The built-in belongs in deferred discovery. Rust account discovery returns before the handoff filter. Keep this tool outside that shortcut. Check paired restrictions, caller identity, active handoff and disabled tools at discovery and invocation. No MCP descriptor added yet.
- Run ac79ebe4 passed 25 library tests, both startup tests and three policy tests. The new listing test failed on the first read. Host umask 0002 produced a group-writable fixture. TypeScript writes 0600 and the native reader rejects shared writes (efcc843f, 26fe6106). Both registries also attach pageLinks (72318558, ae6b65ee). Updated only the test to require rejection at 0660 on Unix, the full response including the Settings link at 0600, and denial after disabling. Repeated the warm command above in 99899de5. Keep section 40 open until the binary passes.
- Run 49b62f43 passed all 31 regressions, API inventory check and matrix regeneration/check at 747/749. Native preflight failed again (d2368bdc) with 538 live sources, 523 recorded, 15 missing mappings and 52 changed references. Left unrelated build-tools path edits in native-coverage.json untouched. Await separate contract coverage before reporting its result.
- Recovery verification on 3977ac9c0 with local chat handoff edits. Rechecked the TypeScript owner filter in `createUtcpListManualsTool` against `runtime/utcp.rs`. Repeated the warm command above (01a2b746-ae25). `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs` passed 31 regressions. `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed with 15 missing and 52 changed references (538 live, 523 recorded). Separate `node tests/contract/run.mjs coverage` submitted in 01a2b747-66e4. No fingerprint updates.

### Shutdown inventory review · 2026-12-27

- `node packages/gateway-rust/tooling/api-inventory.mjs --check` failed after chat handoff changes. Reviewed `--write` diff (01a2b749-4643). The only new entry was `chat.shutdown`, plus line shifts for existing timers. TypeScript persists this internal checkpoint and excludes it from replay. The `offline_node_history_import` binary tests passed (01a2b73d-9b4d), including one restart after a matching shutdown. They do not prove a broadcast. Retained the candidate without coverage credit. Strict OpenSpec passed. `node packages/gateway-rust/tooling/matrix.mjs`, its `--check` and the API inventory `--check` passed at 747/750 (01a2b749-e08e). Desktop IPC, shutdown and configured connections remain open.
- Next verify local MCP manual discovery against the existing binary and after the scoped adapter change. Keep grants and handoff restrictions intact.

### Owner-only listing and local MCP · 2026-12-27

- Recovered section 40 from the terminal receipt and .jait/artifacts/manual-list-current.log. The warm run 01a2b746-ae25 passed 25 library, two startup and four policy tests including owner-only listing. The prior inventory and matrix checks passed at 747/750.
- Contract coverage failed separately. The watcher for 01a2b747-66e4 closed, but .jait/artifacts/manual-list-coverage.log ends with a stale inventory error. It lists 28 unmapped gateway files, 144 changed sources and 41 invalid parity claims including missing reports. Native preflight via `node packages/gateway-rust/tooling/check-native.mjs --preflight` (f1b34acf) failed with 539 live versus 523 recorded, 16 missing mappings and 53 changed references. No fingerprints refreshed.
- Section 41 baseline `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` failed at full catalog discovery (01a2b74b-11ad). Compared createUtcpListManualsTool and the existing owner-filtered loader. Added deferred local discovery with explicit identity, excluding ACP and paired grants before both discovery and dispatch. The ordinary handoff, disabled tool, project authority and consent checks still apply. Submitted the same warm command as section 40 followed by the MCP test (8d49ead6). Keep configured connections open pending real startup discovery and approval.
- `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs` exposed an unreviewed same-origin pairing helper (dbcb81a7) and a changed CLI query (703f6a8b). Reviewed GET details and POST decisions against routes/node_pairing.rs and the two authentication calls. ChatGateway.listSessions still targets GET /api/sessions with active status and bounded limit. It includes projectPath for scoped node chats with a project, parsed in routes/terminal_chat.rs. Retained exact call counts and expressions.
- First scan (79ca1cd4) matched the approval request to /api/nodes/:id/credential by overlapping wildcards. The Rust application merges node_pairing::router. After checking that merge, used exact paths and methods for creation, details and decisions. `node packages/gateway-rust/tooling/api-inventory.mjs --write` (7dca8637) retained the pairing base and separated GET and POST on the request. Compared every previous HTTP, WebSocket and service row to HEAD (822d70fc). All 750 are unchanged. The three new client routes have no credit yet. Next run terminal_pairing_requires_browser_approval_and_revokes_both_credentials through the warm runner and review each handler before attaching evidence.
- Section 43 passed 33 inventory regressions, strict OpenSpec and `node packages/gateway-rust/tooling/api-inventory.mjs --check` (0502ef7b). Matrix generation, check and whitespace checks passed at 747/753 (24292294). No new binary credit.
- `python3 scripts/artifact-retention.py --run pairing-client-review -- node_modules/.bin/vitest run --no-cache packages/gateway/src/node-browser-approval.test.ts` passed both terminal approval checks (8e918af8). Reviewed start, authenticated details and decision in node_pairing.rs against the browser and terminal. The test in binary_node_credentials.rs checks missing authentication, wrong origin, wrong code, allowed permissions, denial, expiration, secret-bound polling and revocation. An earlier build (run-YGf8Vw) failed to read SQLite COUNT as u64. The existing i64 correction belongs to another edit. Preserve it and await the already submitted warm run run-FoweYK before mapping.
- Correction to the CLI review above. ChatGateway.request rewrites api/ to api/terminal-chat/ for scoped node credentials. `python3 scripts/artifact-retention.py --run terminal-session-query -- node_modules/.bin/vitest run --no-cache packages/cli/src/lib/chat-gateway.test.ts` passed nine tests, followed by strict OpenSpec (428e41e0). The new test checks both URL forms, encoded folder, active status, limit bounds and filtering. The ordinary endpoint remains in the inventory. The scoped list appears only in Rust-only references. Review that method separately and verify folder isolation in the binary before credit. The existing pairing test creates sessions but never lists them. Source drift remains at 16 missing and 53 changed in the last preflight.

### Scoped terminal session listing · 2026-12-27

- Reviewed ChatGateway.request and listSessions, the application merge and terminal_chat.rs. One reviewed CLI request has two destinations. Added an exact GET for the scoped form. The SQL checks session and project owner, device, active status, matching roots and optional folder before applying the limit.
- Section 44.1 passed all 34 tests in `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws}.test.mjs` after `node packages/gateway-rust/tooling/api-inventory.mjs --write` (3892d637). Strict OpenSpec, inventory --check and matrix generation and --check passed (b80b9c60). Compared the full previous rows including binary evidence. All 548 HTTP, 164 WebSocket and 41 service rows were unchanged. The new GET remains untested at 747/754.
- Next extend assert_terminal_device_chat after the pairing run releases its inputs. Check both same-folder IDs, exclude a different folder on the device and a gateway session at the same path, then verify the limit. No new binary credit. Last native preflight had 16 missing and 53 changed references. Contract coverage separately reported 28 unmapped files, 144 changed sources and 41 invalid claims.

### Credential separation and recovery replay · 2026-12-27

- Recovered the MCP run from run-br4qgY/run.json and validation.log (caecc5d8). The section 41 warm command exited 0 with 25 library, two startup and four policy tests. The terminal receipt 8d49ead6 lost its exit status after printing the passing MCP test. Included utcp-mcp.test.mjs in the regression suite for an independent receipt. This only proves local listing.
- Pairing run-FoweYK failed at binary_node_credentials.rs:2470 (101). Both ws.ts authenticateClient and Rust ws.rs reject an invalid supplied credential with an error and close 4001. The test expected an anonymous greeting. Required the exact error code, message and close frame before checking separate node authentication. Preserved the SQLite i64 correction. Added both folder lists, a one-row limit and exclusion of a gateway session with the same path. Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_node_credentials -- terminal_pairing_requires_browser_approval_and_revokes_both_credentials` (d79d3323, run-GjhhOJ).
- TypeScript chat.ts filters chat.shutdown from replay. Rust routes/chat_events.rs selects rust.chat.stream. Strict OpenSpec and `python3 scripts/artifact-retention.py --run shutdown-replay -- node_modules/.bin/vitest run --no-cache packages/gateway/src/routes/chat-crash-recovery.test.ts -t shutdown` passed three selected cases (fe00da07). Extended imported recovery to check history, replay from zero through done and socket frames through session acknowledgement and hydration. Nightly rustfmt was unavailable, so used stable rustfmt. Submitted the same nightly runner settings with `test -p jait-gateway --test binary_thread_routes -- offline_node_history_import` (65a13958, run-gVqXFT). No evidence of a gateway broadcast for either shutdown or the desktop notification. Keep both candidates visible.
- Next review both binary results before mapping any method. Last native preflight still has 16 missing and 53 changed references. Contract coverage separately has 28 unmapped files, 144 changed sources and 41 invalid claims.
- Section 41 verified. Strict OpenSpec, `node --test packages/gateway-rust/tooling/{client-inventory,matrix-map,api-inventory-ws,utcp-mcp}.test.mjs` (35 passed) and `node packages/gateway-rust/tooling/api-inventory.mjs --check` exited 0 (d072ccf3). Matrix generation and check passed at 747/754 (ee29f259). Local manual listing does not establish startup discovery.
- Both offline history import tests passed (65a13958), including the new reconnect checks. This verifies privacy through subscription hydration, not a shutdown broadcast. Retained the candidate and updated the open-interface note.
- Section 46 compared index.ts and UtcpManager.connectAll with runtime/application.rs. TypeScript attempts enabled manuals with the saved owner, checks approval against the returned definitions and leaves changed tools pending. Rust still inspects offline. Extended `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (f4d2e012, passed) across two graceful restarts with a disposable database. Owner-only listing, missing-session denial, stored disablement, unchanged file contents and zero contacts to a local listener passed. Real startup discovery and approved registration remain open.
- Concurrent pairing edits now use a browser decision with the requested project path and no typed code. The earlier wrong-code observation describes the previous version only. Reviewed current approval UI, terminal poll and Rust handler (545c2ff3, 40f22cea). Verify current binary inputs before assigning credit.
- Section 44 passed the current warm pairing test (d79d3323). Confirmed the actual test executable contained the updated approval assertions and the second project fixture (ca74b541). It covered creation, authenticated preview and decision, rejected unauthenticated and cross-origin decisions, permission selection, protected polling, credential separation, scoped folder filtering and limits, revocation, denial and expiry. Strict OpenSpec and `python3 scripts/artifact-retention.py --run current-pairing-contract -- node_modules/.bin/vitest run --no-cache packages/gateway/src/node-browser-approval.test.ts packages/cli/src/lib/chat-gateway.test.ts` passed 11 tests (8c4dbb0c). Added exactly three pairing methods and GET /api/terminal-chat/sessions to binary-test-evidence.json. Compared all 754 entries after regeneration (69802431). Only those four changed and all other entries kept their existing evidence.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (4c8cffa4, counted in 19906604). Of 539 live sources, 16 have neither native mappings nor inventory rows and 53 recorded references changed. No fingerprints refreshed. Submitted `node tests/contract/run.mjs coverage` separately (08bbdda7). Next review the configured connection transport and keep both internal event candidates visible.
- Sections 44–46 passed `node packages/gateway-rust/tooling/api-inventory.mjs --write`, all 35 regression checks from section 41 including the extended restart test, and the inventory --check (db487e4e). `node packages/gateway-rust/tooling/matrix.mjs`, its --check and whitespace checks passed (7b03ddd2) at 751/754. All 549 HTTP methods have a test mapping. The two event candidates and configured connections remain open.

### Named loopback manuals · 2026-12-27

- Section 47 compared utcp-bridge.ts isLoopbackHostname and guardUtcpHttpRequest with the Rust scoped loader, loopback listener and vault fixture (2aaf7955, 463324a0). TypeScript accepts localhost subdomains and bars remote manuals from directing calls there. Added that distinction to plain-template classification. Only the injected test transport pins the parsed hostname to a supplied loopback socket. The production binary stays offline and does not resolve secrets. The binary fixture distinguishes tools.localhost from tools.localhost.example.
- `python3 scripts/artifact-retention.py --run utcp-address-policy -- node_modules/.bin/vitest run --no-cache packages/gateway/src/tools/utcp-bridge.test.ts -t 'blocks a public hostname|blocks credential-bearing URLs'` passed both selected tests (e9291acf). Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --no-fail-fast -- utcp_intake utcp_digest binary_startup_requires` (0cb26494). Submitted strict OpenSpec, verify-utcp-discovery.mjs, the 35 regressions and API inventory check (842a54b1).
- Next exercise mixed address answers before any connection. The existing external MCP wire code validates each address and pins at most 32 with no proxy or redirect (b400e38c). Preserve the distinct UTCP owner and local authority rules. No configured service credit. Native preflight remains blocked on 16 missing and 53 changed sources. Contract coverage run 08bbdda7 is separate.
- Section 47 strict OpenSpec, `python3 scripts/artifact-retention.py --run named-loopback -- bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs`, 35 Node regressions including restart isolation, and API inventory --check passed (842a54b1). Matrix generation and check passed at 751/754 (d220305d). Await the named listener and startup results before modifying their inputs.
- `node tests/contract/run.mjs coverage` failed (08bbdda7). The saved paired-contract-coverage.log contains 30 unmapped gateway files, 148 changed sources and 41 invalid parity claims (65f72b43, f2ea41ae). This run predates the new mixed-address test. Native preflight separately reported 16 missing mappings and 53 changed sources. Both remain blockers.
- Section 48 reviewed guardUtcpHttpRequest and the external MCP client (65f72b43). Strict OpenSpec and `python3 scripts/artifact-retention.py --run mixed-address-policy -- node_modules/.bin/vitest run --no-cache packages/gateway/src/tools/utcp-bridge.test.ts -t 'blocks mixed public|blocks a public hostname|blocks credential-bearing URLs'` passed all four cases (a397f6ed). The injected resolver returned a public IPv4 address and IPv6 loopback in each order. TypeScript rejected both. Next verify the complete set in the Rust fixture before constructing the client.
- Section 47 completed (0cb26494). All 26 library tests and both binary startup tests passed, including named loopback and offline intake.

### Complete address validation · 2026-12-27

- Section 48 checked the TypeScript lookup callback, Rust external MCP transport and shared address guard (b184b02e, 79b3000f). The isolated discovery fixture now validates all supplied sockets before pinning them to the parsed host. Tests cover both mixed orders, private addresses, exact literal and port matching, empty results, the 32/33 boundary and remote HTTPS. Public cases construct builders only. The local listener accepts only the injected loopback target. No production networking or vault access.
- Nightly rustfmt unavailable (b9dee044). Used installed rustfmt and submitted the section 47 nightly warm command unchanged (dc9836cd). Submitted strict OpenSpec, the Bun discovery verifier under retention, the section 41 Node regressions and API inventory check (402c43da). Matrix regeneration and --check passed at 751/754 (156de724). Native preflight remains blocked on 16 missing and 53 changed sources. Last separate contract coverage failed on 30 unmapped, 148 changed and 41 invalid claims.
- Next verify the results, then compare startup selection and approval against the saved configuration before connecting any runtime path. The current production inspect function only emits aggregate counts. No configured connection or internal event credit.
- Section 48 passed all 27 library tests and two startup binary tests (dc9836cd). Strict OpenSpec, the Bun discovery verifier, 35 regressions and API inventory check passed (402c43da). The startup comparison (124db8d8, 41a00998) shows TypeScript uses the saved owner without prompting and registers only after checking the current attempt, configuration and approved digest. Rust batch installation is still test-only and inert. Production startup remains offline.

### Internal event evidence · 2026-12-27

- Section 49 reviewed desktop shell.rs, useUICommands.ts, ws.ts, chat.ts and the two Rust socket tests (4d3ee9d2, 124db8d8, 4394df7a). Desktop IPC prompts re-registration via node.hello and the gateway sends node.updated. chat.shutdown is a stored recovery checkpoint excluded from replay. Neither has a verified TypeScript broadcast. The two positive node mappings remain separate.
- Strict OpenSpec and section 48 matrix regeneration and --check passed (5d542fc7). Added wsExclusions with the same enabled-test validation as the positive manifest. The two focused evidence tests passed (041208c2). Conflicting mappings, ignored or missing tests and duplicate or unknown keys are rejected. No change to positive coverage or source fingerprints.
- Submitted the warm nightly runner with section 47 settings and `test -p jait-gateway --test binary_ws_messages --test binary_thread_routes --no-fail-fast -- desktop_worker_sharing_refresh_preserves_terminal_denial offline_node_history_import` (078337a4). Submitted API inventory --write with an in-memory comparison, `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory}.test.mjs` and inventory --check (88690e8f). Next verify results and keep the two internal candidates open unless the TypeScript wire contract changes. Configured startup remains open. Last preflight found 16 missing and 53 changed sources. Contract coverage separately found 30 unmapped, 148 changed and 41 invalid claims.
- Section 49 binary run 078337a4 passed both history tests and the desktop refresh test. Comparison 88690e8f verified that removing only the two new exclusion annotations in memory reproduced the entire original inventory. The combined run failed 1 of 55 regressions before inventory --check. Diagnostic 227639d6 isolated api-inventory.test.mjs:43. It compared 12 operations with 11 paths. NodePairingApproval.tsx reads and decides on the same encoded URL (81124fa2). Replaced that comparison with exact path-set equality plus a sorted list of all 12 method/path pairs (350fa6fc), preserving duplicate detection and existing gates. Strict OpenSpec passed (cb4d611f).
- All 55 regressions and API inventory --check passed (d8009b04). Matrix regeneration and check use the same commands as section 48. Separately, gateway/bin/node-browser-approval.mjs uses POST /api/nodes/pairing/{}/poll and GET /api/terminal-chat/auth/settings outside the current client scan roots (673ed259, 64c3bb4a). Review those separately before adding mappings. Next bring the saved owner API-key header configuration into the offline metadata path without opening a connection.
- Section 49 matrix write and --check passed (a898cff8), 751 of 754.

### Default API-key header listing · 2026-12-27

- Section 50 compared normalizeCallTemplate, normalizeConfig, createUtcpListManualsTool and the Rust scoped reader (fd9cf960, b2bd0127, 99b16fe4). The TypeScript writer duplicates the default placeholder into auth and auth_tools. The owner sees variable names only. Strict OpenSpec passed (735acdbc). The real TypeScript writer, loader and listing passed with three owner rows via `python3 scripts/artifact-retention.py --run header-metadata -- bun packages/gateway-rust/tooling/verify-utcp-storage.mjs` (f2e8522b). The old Rust binary failed `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` on exactly the missing header row (47d0cd3e).
- Extended the Rust listing predicate only. HTTP fixtures include a literal, conflicting auth fields, an unmapped key and a foreign owner. Startup is still offline. Submitted the section 47 warm settings with `test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest binary_startup_requires` followed on success by the same MCP regression (20ac3fac). Next record both results, then review the two terminal client calls outside the scan. Native preflight still has 16 missing and 53 changed sources. Contract coverage last reported 30 unmapped, 148 changed and 41 invalid claims. No positive coverage added.

### Terminal approval client · 2026-12-27

- Section 51 compared the terminal client, Rust authorization, polling and binary_node_credentials fixtures (d7eaad34, bff3c484, 494a2594). The saved approval check uses a scoped chat token. The settings response omits API keys. Polling requires the distinct request token, a matching unexpired request and an active node for approved results. The binary test checks successful settings, rejected poll tokens, denial, expiry and rejection of both credentials after revocation.
- Strict OpenSpec passed (a99a26ba). All six cases passed with `python3 scripts/artifact-retention.py --run terminal-approval-routes -- node_modules/.bin/vitest run --no-cache packages/gateway/src/node-browser-approval.test.ts` (7d936ed8). The scanner previously saw only the base URL in all three request calls (f4b1d2b9). Added explicit review of the second argument and of the wrapper fetch. Submitted the section 47 nightly warm settings with `test -p jait-gateway --test binary_node_credentials -- terminal_pairing_requires_browser_approval_and_revokes_both_credentials` (976c14c4). Submitted the focused scanner mutation test and inventory --write with a full prior-entry comparison (3b3fa2f6). Require both before mapping. Native preflight remains blocked on 16 missing and 53 changed sources. The previous contract gate found 30 unmapped, 148 changed and 41 invalid claims before the test edit.
- Section 50 completed (20ac3fac). All 27 library, two startup and one authenticated HTTP binary tests passed. The MCP listing regression passed across restarts without connecting or changing the saved file. Section 50 matrix generation and --check passed (f252ba94).
- Section 51 binary run 976c14c4 passed the pairing and revocation test. The focused scanner mutation test and comparison (3b3fa2f6) preserved every previous operation, with one additional client source for pairing start. The only new candidates were POST /api/nodes/pairing/{}/poll and GET /api/terminal-chat/auth/settings. Mapped both to the reviewed test and submitted the inventory write, comparison, section 49 regression suite and inventory check (c7a4bc15).
- Native preflight `node packages/gateway-rust/tooling/check-native.mjs --preflight` reported passed=false with 16 missing mappings and 53 changed sources (d2c5d7d6, 97e7ddae). The shell reported 0 after exit, so the structured failed result is authoritative. Separate `node tests/contract/run.mjs coverage` submitted (29682b80). No reference hashes refreshed. Next check both results and return to production startup for configured manuals, retaining the two internal event exclusions.
- Section 51 completed (c7a4bc15). All 56 regressions and API inventory --check passed. Only the two added routes gained evidence. Matrix generation and --check passed at 753/756 (9d26f03d). Both internal events and configured startup remain open.

### Explicit local review · 2026-12-27

- Section 52 compared TypeScript startup and pending status against Rust application bootstrap, registry and per-call ownership (0aa4ccdd, 0d6724d5, b95f4987). Strict OpenSpec passed (6143bc33). The TypeScript status assertion in `python3 scripts/artifact-retention.py --run local-manual-review -- bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed. The following `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` failed as expected on the prior binary with disconnected status instead of pending review (813cadf6).
- Prepared .jait/artifacts/local-review-wiring.patch and verified git apply --check (fa1a7d9d). The coverage command compiles the gateway dependency (0d6724d5), so keep its inputs stable until it finishes. Next apply the patch, run the warm library, startup, HTTP and MCP checks, verify the isolated selector and reassess. No service credit. Native preflight remains blocked on 16 missing and 53 changed sources. The separate coverage result is pending.
- Contract coverage failed (29682b80). Counted 30 unmapped files, 148 changed sources and 41 invalid claims in section51-contract-coverage.log (703fefe4, 5ee3ff2a). Native preflight separately reported 16 missing and 53 changed sources. Both remain blockers.
- Applied the reviewed local selector patch after coverage finished (5ee3ff2a). The application starts a cancellable review task only for an explicitly selected local endpoint. The owner listing checks the current row against the in-memory result. Documented the opt-in and its limits in the Rust README. Submitted section 50 warm tests and the MCP regression (aed25f78) and the section 51 inventory and regression suite (deff5091). Next verify the response and isolation checks before considering any approved manual. No vault access, execution or service coverage credit.
- Section 52 inventory --check and all 56 regressions passed (deff5091). The first warm run failed to compile both library targets with E0507 in chat_tools.rs (aed25f78). The callback moved shared review state before cloning it. Cloned the handle per invocation before entering the async block and resubmitted the section 50 warm suite followed by the MCP test (8d2de06f). Keep startup.rs and the restart regression unchanged pending this result.

### Changed definitions after saved approval · 2026-12-27

- Section 53 compared UtcpManager.connect, getStatus and createUtcpListManualsTool (f18eb216, 16ffff92). Strict OpenSpec passed (c1a069cd). The injected TypeScript startup and owner listing in `python3 scripts/artifact-retention.py --run changed-local-approval -- bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (4ad02e9f). A changed descriptor keeps the saved approval but requires review, reports zero tools and exposes no manual to a different owner. Next bind an optional selector digest to the exact saved approval and verify stale rejection through the binary. Native preflight remains blocked on 16 missing and 53 changed sources. Contract coverage separately reported 30 unmapped, 148 changed and 41 invalid claims. No new credit.
- Section 52 passed on retry (8d2de06f, section52-retry.log). All 28 library tests, two startup cases, authenticated HTTP listing and the MCP restart regression passed. Marked 52.1 complete.
- Section 53 added exact saved approval matching and rejection of null, malformed, missing or mismatched selectors. The MCP restart fixture uses the TypeScript digest before adding the changed description. It checks request count, no credentials, unchanged disk contents, zero tools and pending review. Default rustfmt succeeded after nightly rustfmt was unavailable. Submitted the section 50 nightly warm command and MCP regression (19bffcf7, section53-warm.log). Leave 53.2 unchecked pending both.
- Section 49 regression command passed all 56 tests and api-inventory.mjs --check passed (fb8fccdc). Rechecked chat.ts persistence and replay filtering, shell.rs emitters and useUICommands.ts (dd63eea3, 9e3d19d1). Both internal events remain in the inventory without broadcast credit. Running node packages/gateway-rust/tooling/matrix.mjs and its --check passed at 753/756 (9e3d19d1). Last native preflight found 16 unmapped and 53 changed sources. Separate contract coverage found 30 unmapped, 148 changed and 41 invalid claims. Next verify the restart test, then check the unchanged approval branch against the same fixture before enabling any registration. No service credit.
- Section 53 passed (19bffcf7, .jait/artifacts/section53-warm.log). All 28 library tests, two startup tests, one HTTP binary test and the MCP restart regression passed. The previous approval survives a changed response without publishing any tool. Next verify a positive match after review finishes.
- Section 53 matrix generation and --check passed at 753/756 (86624518).

### Unchanged approved definitions · 2026-12-27

- Section 54 verified UtcpManager.connect, getStatus and createUtcpListManualsTool (000eda17, 00388413). Strict OpenSpec passed (bcc3f509). The injected matching approval in `python3 scripts/artifact-retention.py --run matched-approval -- bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (24217ff5). TypeScript registered the tool, showed one tool to its owner and hid the row from a different owner. Removal cleared only that manual.
- Rust emits a fixed stderr event on a matching digest in the opt-in local review. The restart test waits for that event before checking the disconnected listing and absence of the tool. Submitted the section 50 nightly warm tests followed by `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (fabd9c37, .jait/artifacts/section54-warm.log). Section 49 inventory regression suite passed all 56 tests and api-inventory.mjs --check passed (02be9361). Matrix generation and --check passed (9718954d) at 753/756. Native preflight last reported 16 missing and 53 changed sources. Contract coverage separately reported 30 unmapped, 148 changed and 41 invalid claims.
- Next verify the binary result. Before publication, address the reviewed input boundary (68a634cd, 69e93b3e, 9718954d, 1dcfa011). TypeScript validates and coerces inputs. Rust checks for changes to reviewed arguments only for MCP. Test UTCP rejection of changed arguments with an isolated handler while retaining MCP error text, built-in behavior and owner restrictions. Rust has no live UTCP registration. No new service credit.

- Section 54 passed (fabd9c37, log checked in f05b5de2). All 28 library, three binary and one MCP test passed, including completed matching review without publication.

### Reviewed UTCP arguments · 2026-12-27

- Section 55 strict OpenSpec passed (32ed6ef8). Verified validateToolInput assignment in validate.ts and the remote tool wrapper (b19f1a4d). The fixture in `python3 scripts/artifact-retention.py --run utcp-input-types -- bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (c14b31d5), confirming conversion of strings to integer and boolean. Keep registry.rs stable until the section 54 build finishes. No gate changes.
- Section 55 validates a separate UTCP wire copy before dispatch. Nested object clones share mutable state and value() loses wire information (ff675c53, c3de300a). Added isolated tests for nested boolean and integer coercion, valid arguments, malformed schemas, MCP messages and built-in conversion. Stable rustfmt passed after the nightly formatter was unavailable. Submitted the section 50 nightly runner with `test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit binary_startup_requires` followed by `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (1cfd79d7, .jait/artifacts/section55-warm.log). Verify before closing 55.2.
- Section 49 inventory suite passed all 56 tests and api-inventory.mjs --check passed (8def6c27). Rechecked chat.ts persistence and replay exclusion, desktop shell emitters and useUICommands.ts (20fde716, 77f506da, e6e8c92d). Neither internal event has a TypeScript gateway broadcast. Keep both candidates open. Last native preflight reported 16 missing and 53 changed sources. Separate contract coverage reported 30 unmapped, 148 changed and 41 invalid claims. No new service credit.

- Section 55 passed (1cfd79d7). All 30 library tests including reviewed arguments, three binary tests and the MCP regression passed. Matrix generation and --check passed (9b00ea5b) at 753/756.

### Superseded local discovery · 2026-12-27

- Section 56 strict OpenSpec passed (ff5fb3a8). TypeScript connect checks the attempt and config after openManual returns (04281f64), verified by the delayed replacement fixture (b18919a0, c14b31d5). Rust start_review selects only before sending (c3edce5d). Next recheck the complete saved selection after a delayed reply and verify both outcomes through the isolated binary without registering tools.
- Section 56 reproduced the race with `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (801a2f67). After the loopback server replaced only the manual name, the previous binary emitted utcp.review-matched. The startup task now repeats the bounded scoped read and selection, checks cancellation and drops a changed or unreadable row before either completion (a7bbb5a7). The test covers both kinds of response and restores the row after completion to expose stale pending state. A change reverted before the second read is undetectable. No live registration.
- Submitted the section 55 nightly command and MCP test (24ddda00, .jait/artifacts/section56-warm.log). Matrix generation and --check passed at 753/756 (ce4fec41). Native `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (c0275455, b1170015). The same 16 sources lack mappings and reference rows, including utcp-bridge.ts, utcp-server-tools.ts and utcp-vault.ts. Another 53 references changed. Separate contract coverage last reported 30 unmapped, 148 changed and 41 invalid claims. No fingerprints changed.

### Responsibility service inventory · 2026-12-27

- Expanded `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory,services-inventory,ws-inventory}.test.mjs` failed one of 71 tests (73ae00c2). The service test still expected 40. Reviewed the added runner in 35223c7b6 and the live startup and execution timers (74ca1962, 4e011996). The startup timer runs every two seconds. Each job clears its authorization check in finally. Assert 41 unique services and distinct timer sites. The reviewed inventory and exclusions are unchanged.
- Submitted strict OpenSpec (302e8cac), the expanded suite followed by api-inventory.mjs --check and matrix generation and --check (25408d0a), and the section 55 nightly runner with `test -p jait-gateway --test binary_boot_services -- responsibility_webhook_and_private_runner_through_the_binary --exact` (a96846e8). Next confirm each result separately and recheck contract coverage before reviewing the remaining configured service.
- Strict OpenSpec passed (302e8cac). All 71 expanded regressions passed, followed by API inventory check and matrix regeneration and check (25408d0a). The matrix retains 753/756 mappings, 16 unmapped sources and 53 changed references. Responsibility binary verification remains separate.

### UTCP dispatch ownership · 2026-12-27

- Reviewed TypeScript callTool and assertOwner, Rust chat_tools.rs, registry.rs and registry_owner.rs (7d0a6b59, 4eba5086, 1b1da971, 4187b642). TypeScript registers only after checking all names and reopens the manual on each invocation to compare definitions. Rust startup discards matching definitions. The shared chat registry mounts the listing handler and filters discovery, but its local request queue dispatches by name. Check the user from the authenticated execution context there before any UTCP handler. Keep production registration off until settings access, vault scope, consent and definition revalidation are verified. No coverage credit for this preparation.
- Sections 56 and 57 completed on the unchanged Rust inputs (4dacab80). The section 55 nightly command and MCP regression passed (24ddda00) with 30 library tests, two startup tests, one tool policy test and the delayed MCP cases. The exact responsibility binary test passed (a96846e8). Marked 56.2 and 57.2 complete.
- Prepared .jait/artifacts/section58-owner.patch and verified git apply --check (efcf81be). No source change during contract coverage. The unqualified openspec package failed before Vitest ran (4216da85). Submitted OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict and python3 scripts/artifact-retention.py --run utcp-owner-dispatch -- node_modules/.bin/vitest run --no-cache packages/gateway/src/tools/utcp-bridge.test.ts -t 'does not allow another user' (89cb2477). Next confirm both and the independent coverage result before applying the patch.
- Strict validation and the selected TypeScript owner test passed (89cb2477). Another user could neither discover nor invoke the tool. The test confirmed the call count stayed unchanged.
- Applied the reviewed patch after coverage finished (c55c92af, 2e90664a). The registry queue checks the authenticated execution user against the same UTCP metadata as discovery. The in-memory test supplies the owner's identifier in arguments even for another user. It also checks empty identity, absent and invalid metadata, a matching user and a built-in control.
- Stable rustfmt --edition 2024 --check on both registry files passed. All 71 section 57 inventory regressions passed, followed by `node packages/gateway-rust/tooling/api-inventory.mjs --check`, `node packages/gateway-rust/tooling/matrix.mjs` and its --check (193bf414, a8c98505). Still 753/756. Neither internal event has a TypeScript gateway broadcast. Configured tools remain unpublished.
- Native `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (17e95c00, 6f5b0311). The same 16 sources need both mappings and reference rows. Another 53 references changed. Separately, `node tests/contract/run.mjs coverage` before the dispatch edit failed (692a3abc, c55c92af) with 30 unmapped files, 148 changed sources and 41 invalid claims across three test files. No fingerprints refreshed.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit binary_startup_requires tools::registry_owner:: tool_discovery_respects_visibility_over_http_and_mcp` followed on success by `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (e4e7c1b4). The binary checks cover offline startup, authenticated manual listing and catalog visibility. The new direct dispatch test uses an isolated handler.
- `timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (8a71fab4), including all 11 call checks. Reviewed the TypeScript MCP request context and Rust channels_mount.rs (8603ba96, c7dfc57f, 9d49f670). Listing needs a user. Calling a remote tool from MCP additionally needs authenticated settings access. The ordinary Rust MCP execution origin carries no such proof, and McpAccount is reserved for account settings. Next verify the warm result, then test refusal at that boundary without granting new authority or changing listing.
- Verified e4e7c1b4 exit 0. All 40 library tests, four binary tests and the MCP listing test passed. The direct call used a local handler. The two WebSocket candidates already have exclusion tests (e7559959 and section 49). No new broadcast claim.

## 59. MCP settings access at UTCP dispatch

- Reviewed utcp-bridge.ts assertOwner, shared call fixtures, channels_mount.rs and ExecutionOrigin (5094a305, 9aa3b717). TypeScript checks ownership first. MCP must additionally present authenticated settings authority. The ordinary Rust origin lacks proof and McpAccount is reserved for personal settings. OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict passed (79f7e4d9).
- Added the origin check and in-memory direct-call assertions for both origins and an owner mismatch with settingsAccess in input (ff536391). No changes to listing, consent or tool publication. Stable rustfmt --edition 2024 --check and timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed including 11 call cases (d8d434e3).
- Submitted the exact section 58 nightly warm runner and subsequent MCP listing command (847a146a). Await these before marking 59.2 and 59.3. All 71 section 57 inventory tests passed, then node packages/gateway-rust/tooling/api-inventory.mjs --check and matrix.mjs generation and --check passed (f296004a, 32425a93). 753/756 mapped. The two non-broadcast candidates and configured connections remain open.
- Last native preflight failed on 16 missing and 53 changed sources. Separate contract coverage failed on 30 unmapped, 148 changed and 41 invalid claims. No fingerprint updates.
- Next verify the approved collision fixture through startup (826cd5ad, 3fd18edd, 32425a93). TypeScript normalizes ping and fixture.ping to utcp.fixture.ping and rejects the whole batch. Rust checks raw names and the digest, but normalized collision detection only runs in a test registry. Exercise the opt-in binary with the fixture manual ID, assert a bounded rejection and no publication, and share name validation without enabling execution.
- Warm run 847a146a failed during test compilation (E0308). Converted the expected error string to Utf16Text in the assertion (276cfc80). Retest combined with section 60 below.

## 60. Reject approved startup names that normalize to the same tool

- Reviewed TypeScript utcpToolName and registerUtcpTools and the shared collision fixture (2e6cf2ae, b4591137). OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict passed (276cfc80). timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed including collision, consent and all 11 call cases (98669721).
- node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs reproduced a false match against the prior binary (32db06e1). The approved fixture returns ping and fixture.ping. Both resolve to utcp.fixture.ping. Shared normalization with the offline batch and checked uniqueness after digest approval. Revalidate the saved row before emitting the fixed diagnostic. No registry publication or default network access. Stable rustfmt checks passed (1ac3270e).
- Submitted the exact section 58 nightly warm runner and MCP command (f203a549) for both sections. Section 57 inventory suite, node packages/gateway-rust/tooling/api-inventory.mjs --check, node packages/gateway-rust/tooling/matrix.mjs and its --check passed (4321d40e). Still 753/756, including both non-broadcast candidates and configured connections in the denominator.
- Native node packages/gateway-rust/tooling/check-native.mjs --preflight returned passed=false in .jait/artifacts/section60-preflight.log (361f1dcf, shell wrapper exited 0). The same 16 sources lack mappings and reference rows, 53 references changed. Separate node tests/contract/run.mjs coverage submitted (ed4d1266, .jait/artifacts/section60-coverage.log). Previous counts 30 unmapped, 148 changed, 41 invalid claims.
- After verification, test owner-visible collision status. TypeScript getStatus and utcp.list_manuals expose error with zero tools for a failed approved registration (a52f6762, 8147babd, 6356aa86). Rust currently keeps the disconnected listing. Scope any error to the exact unchanged row and authenticated owner, keep diagnostics free of manual data and do not expose tools.
- Verified f203a549 exited 0 after the type correction. All 40 library tests, four binary tests and the MCP startup and listing regression passed, including denial precedence and the exact fixed collision event. Sections 59 and 60 verified.

## 61. Owner-visible collision status

- Reviewed getStatus, registration failure, authenticated listing and current Rust handling (abed8a08, e1914ec7, 49665c96). OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict passed (2497cce6).
- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed, including the new exact owner response, other-user exclusion and no partial registration. The following node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs failed against the previous binary as expected (9936e402). Rust returned disconnected instead of error and omitted the collision message.
- Prepared .jait/artifacts/section61-listing.patch and verified git apply --check (09fab064, d4f5dbfb). Keep Rust inputs stable during section 60 contract coverage. The patch retains only a bounded tool identifier in the owner error, uses a generic fallback for unsafe names and emits no identifier in diagnostics. Next inspect ed4d1266, record coverage separately, recheck and apply the patch, run section 58 warm tests plus MCP and section 57 inventory and matrix checks. Last preflight still has 16 missing and 53 changed sources. No service credit.
- Contract coverage before the listing edit (node tests/contract/run.mjs coverage, ed4d1266) exited 1. Correction to earlier summaries from the saved log (4e97c97a, 8d4be0b5, 3093538e). In addition to 148 changed sources, 30 unmapped files and 41 invalid test claims, 108 source reviews failed because one frozen source-review report is missing. Of the 41 test claims, 35 depend on a missing contract report and six control-access.test.ts cases lack successful TypeScript backend evidence. Do not refresh fingerprints or substitute new reports for missing historical evidence.
- Rechecked and applied the four-file patch (2325ba76). Stable rustfmt --edition 2024 --check --config skip_children=true and git diff --check passed. Submitted the section 58 nightly warm runner and MCP regression (cba56b09). Test scope includes unsafe names, zero published tools, duplicate rows, ownership and replacement.
- All 71 section 57 inventory tests passed (5afa902e). node packages/gateway-rust/tooling/api-inventory.mjs --check, node packages/gateway-rust/tooling/matrix.mjs and its --check passed at 753/756. Native node packages/gateway-rust/tooling/check-native.mjs --preflight exited 1 (08745ea3). 16 missing components also lack inventory entries and 53 references changed. The two WebSocket candidates must retain separate exclusion evidence under OpenSpec (f319e04b).
- Next verify the warm result, check the exact report search (14d3a022), then address the configured connection gap. TypeScript resolves mapped owner variables without prompting at startup. Rust still excludes mapped templates from plain_get and compiles the dedicated vault resolver only in tests (39fcbecc, 3093538e). Preserve the credential-free local selector, default offline behavior and consent. No configured service or broadcast credit.

- cba56b09 exited 0. All 41 library tests, four binary tests and the MCP regression passed. The report search was still running at inspection. Next check namespaced header metadata.

## 62. Namespaced vault variables in owner listings

- Reviewed utcp-vault.ts, utcp-bridge.ts and the scoped HTTP and MCP checks (ec1e7eee, 2f1c1856, c363f6e0, 06bf0a8c). TypeScript doubles underscores in the template name before prefixing the variable. Strict OpenSpec validation passed (138d1794).
- python3 scripts/artifact-retention.py --run utcp-list -- timeout 20s bun packages/gateway-rust/tooling/verify-utcp-storage.mjs passed. The old binary failed node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs because it omitted team_api (599176bd). Added exact namespaced header matching and an unrelated-prefix rejection case. No vault reads, registration or changes to local review.
- Stable rustfmt passed on utcp.rs. binary_tool_policy.rs still has unrelated formatting differences at 1798, 1875 and 2153. Left those edits intact. git diff --check passed (0e0bddaa, 779f8cea). Submitted section 58 warm tests and MCP (9b6c8065).
- Last native preflight still has 16 missing and 53 changed sources. Contract coverage separately has 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid source reviews. No mapping credit. Next verify the binary result and compare the application secret service with the test-only resolver (44bc1f66) before any configured startup lookup.
- All 71 section 57 inventory tests passed (094d11e0). node packages/gateway-rust/tooling/api-inventory.mjs --check and node packages/gateway-rust/tooling/matrix.mjs followed by --check passed at 753/756.
- 9b6c8065 passed all 41 library, four HTTP binary and one MCP test, including the scoped and unrelated namespace cases. Audit 14d3a022 confirmed 327 coverage diagnostics across the four categories above. Missing reports remain unresolved.

## 63. Offline owner credential check

- Reviewed openManual and JaitVaultVariableLoader against the existing test-only Rust resolver and the application database worker (a8d251ae, 3c281e42, 2b069b70, 113a448e, 437b3f46). OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict and timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed, including exact mapping precedence and zero prompts (e5175feb).
- node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs failed on the previous binary with “no offline vault check” (f252ec41). The new test saves synthetic keys through the HTTP API, checks the owner response through MCP, verifies replacement invalidation and checks both last-use timestamps, pending requests and zero connections.
- JAIT_RUST_UTCP_VAULT_CHECK takes a JSON object with ownerId, id and url. It checks one enabled header manual offline. Both selectors together disable the check and local review. A successful lookup records secret use. Only the availability bit leaves the primary database worker. Errors omit vault names and values. The check never registers tools. Stable rustfmt and diff checks passed (8fc08e4c, e386439f).
- Submitted the section 58 nightly warm runner and MCP regression (dec398c9). Last native preflight had 16 missing and 53 changed sources. Contract coverage separately had 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid source reviews. Next verify both credential outcomes and review owner-scoped approved registration before dispatch. No service credit or change to WebSocket exclusions.
- All 71 section 57 inventory tests and node packages/gateway-rust/tooling/api-inventory.mjs --check passed (e66d4e5c). node packages/gateway-rust/tooling/check-native.mjs --preflight failed (789298d1, 1691facf). The same 16 sources lack component mappings and reference entries, and 53 references changed. Regenerate with node packages/gateway-rust/tooling/matrix.mjs and verify with --check. Inventory remains at 753/756.
- Verified dec398c9 (exit 0). All 42 library tests, four binary tests and the MCP regression passed, including missing and saved exact mappings. Matrix generation and check passed (ca13d432). The registry review (49577dc3, f26635e3) confirms that TypeScript publishes only approved definitions and records failed discovery. Rust still lacks live registration. Next verify failed local reviews without publishing tools.

## 64. Failed local discovery

- Matrix generation and check after section 63 passed (9fd30a2d). TypeScript connectAll records an error for the current attempt (f26635e3). OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict passed (5feeac98). timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed owner-only error and retained approval checks (55d1973e).
- node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs failed against the previous binary with “no failed review result” (1ef36ef1). The selected local review now rechecks the full row before storing a generic failure. It omits server details and leaves the approval unchanged. Stable rustfmt and git diff --check passed (ec0d66cc). Submitted RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit binary_startup_requires tools::registry_owner:: tool_discovery_respects_visibility_over_http_and_mcp && node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs (2ef99cff). Next verify the 503 response and replacement race, then check how the live registry can reject occupied names before publishing a batch.
- node packages/gateway-rust/tooling/check-native.mjs --preflight failed (2ba7c72e). The issues match section 63 exactly, with 16 missing and 53 changed sources. Separately, the last contract coverage run found 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid source reviews. Recheck coverage after the warm build. Keep the two socket exclusions and configured service open.
- node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory,services-inventory,ws-inventory}.test.mjs passed all 71 tests and node packages/gateway-rust/tooling/api-inventory.mjs --check passed (dc6c4716). Regenerate with node packages/gateway-rust/tooling/matrix.mjs and check with --check. Counts remain 753/756.
- Verified 2ef99cff. All 42 library tests, four binary tests and the MCP regression passed. The owner saw a generic error after HTTP 503 with approval retained and no published tool. Replacing the row during the request discarded the failure. Matrix generation and check passed (aeb7e2bf). Next compare the live registry with the isolated batch before enabling registration.

## 65. Approved tool metadata

- Section 64 matrix refresh and check passed (3cdb96b1). Reviewed TypeScript registerUtcpTools, Rust chat_tools, registry and batch (cd10c96f, cd35ec04, dd8c4e20). The serial owner receives an immutable registry. The has check includes compatibility entries. Registration replaces occupied entries, so the complete batch needs validation before any insertion.
- Strict OpenSpec validation and a direct TypeScript batch check passed (c83cdcb2). In 9f1974fa, timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed, including rejection of an approved second tool with object tags and zero insertions. node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs reproduced a false utcp.review-matched on the old binary with the same fixture. A different digest still triggered review.
- Prepared .jait/artifacts/section65-metadata.patch and verified git apply --check (f094aeda). Await node tests/contract/run.mjs coverage (49f1d3c0) before changing Rust inputs. Next apply the patch, run the section 64 warm command and inventory checks, then record results. Native preflight remains blocked on 16 missing and 53 changed sources. No new credit.
- Contract coverage (node tests/contract/run.mjs coverage, 49f1d3c0, exit 1) before applying the patch found 30 unmapped files, 148 changed sources, 41 invalid test claims and 108 invalid source reviews. Grouping by report ID (6351163a, 8eb2f627) identified 108 missing source-review references to 1ca35bb8 and 35 missing contract references to 86f07faf. Six control-access.test.ts cases lack successful TypeScript backend reports. Native preflight separately remains at 16 missing and 53 changed. No fingerprints changed for credit.
- Applied the patch after coverage, ran stable rustfmt and git diff --check (5225a0a6, 648fa05d). Both approved startup and isolated registration now use validated_local_name after digest comparison. TypeScript validates the manual prefix against its ID and attempts wrapping before inserting any tool (967d6988, 566bc476, 83ef0828). The shared fixture tests object tags. Rust also retains stricter wrapper types, including strings for individual tags. No live registration.
- Submitted RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit binary_startup_requires tools::registry_owner:: tool_discovery_respects_visibility_over_http_and_mcp && node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs (5225a0a6). node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory,services-inventory,ws-inventory}.test.mjs && node packages/gateway-rust/tooling/api-inventory.mjs --check passed all 71 tests and inventory check (5fca74d4). Next verify the rebuilt binary rejects the malformed batch while retaining the saved approval and returning a pending review for changed definitions. Then test a second tool colliding with an existing registry entry without overwriting it or inserting the first tool.
- node packages/gateway-rust/tooling/matrix.mjs and its --check passed (4f01c80b), 753/756. The two private event candidates and configured connections remain open. Follow-up review (99b67248) confirmed utcp_intake_batch_collisions already exercises an occupied second name and preserves both ordinary and compatibility handlers in isolation. Skip duplicating it. Next address the production review path, which currently cannot consult the registry owner for occupied names. Keep the check read-only and preserve the stale reply guard.
- Verified 5225a0a6. All 43 library tests, four binary tests and the MCP regression passed. The malformed approved second descriptor produced a generic owner error, no published tools and no approval change. A different digest still prompted review. Matrix check 4f01c80b remains 753/756.

## 66. Explain empty and duplicate manual names

- Verified the registry lifetime (61ecba02, 23ed1d55). Rust constructs a registry for each chat run. The settings list contains project definitions, not an authoritative live registry. Startup cannot query a future run. Keep occupied-name checks at installation and never simulate an empty registry for service credit.
- Reviewed validateManual and openManual against descriptors (0cdd5ac1). OPENSPEC_TELEMETRY=0 npx --offline --yes @fission-ai/openspec validate track-rust-gateway-progress --strict passed (9d7e4951). In 454711c5, timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs passed for duplicate and empty raw names. node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs showed a generic discovery error instead of the owner-facing validation message on the old binary. Corrected the expected listing to retain all four fixture rows (12ab9f28).
- Propagated a typed error before digest comparison without reflecting raw names, changing saved approvals or publishing tools. Kept normalized collisions separate. Stable formatting and git diff --check succeeded. Submitted RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit binary_startup_requires tools::registry_owner:: tool_discovery_respects_visibility_over_http_and_mcp && node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs (5e8abb0a). Submitted node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory,services-inventory,ws-inventory}.test.mjs && node packages/gateway-rust/tooling/api-inventory.mjs --check && node packages/gateway-rust/tooling/matrix.mjs && node packages/gateway-rust/tooling/matrix.mjs --check (77bff1f9).
- Last native preflight failed on 16 missing and 53 changed sources. Separately, coverage 49f1d3c0 failed on 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid source reviews. No fingerprints refreshed. Next verify both results. TypeScript connectAll awaits enabled manuals in saved order (05b9b699). Rust holds one selected result (c35b0fc1). Next test ordered failure isolation across explicitly selected local manuals, preserving offline defaults and per-row owner, endpoint, digest and replacement checks. Keep registration disabled.
- Verified 5e8abb0a and 77bff1f9. All 44 library tests, four binary tests, MCP listing and 71 inventory tests passed. Both name errors preserved sibling rows and approvals. Inventory check, regeneration and matrix check passed at 753/756.

## 67. Ordered local reviews

- TypeScript connectAll awaits each enabled config and connect catches failures per manual (508bbd84, bd4a51e6). Added a failure, disabled sibling and pending review to the injected client. `timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` passed (64c68187). Strict OpenSpec validation passed (1bb59001) with the section 66 command.
- JAIT_RUST_UTCP_LOCAL_REVIEW retains the original selector and accepts an explicit manuals array inside an object. Bound it to eight distinct IDs for one owner, with one write-once result per saved selection. Recheck each snapshot before dispatch and after response. Default startup stays offline. Vault checks remain exclusive. This does not register tools or establish service parity.
- Submitted the same warm Rust filters as section 66 (4880e984) and the same inventory tests, inventory check, matrix generation and check (bacec282). Syntax, scoped diff and formatting checks passed (06780bcf). Next run `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` against the rebuilt binary. Check reverse selector order, invalid batches, independent outcomes and a queued replacement followed by a third request.
- Last native preflight still failed with 16 missing and 53 changed sources. Separate coverage failed with 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid reviews. Preserve the two private WebSocket candidates and keep service evidence open.
- Verified 4880e984 with 44 library and four binary tests passing. The rebuilt gateway passed `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (dc74b794). Reversed selectors yielded requests in file order. The first failure remained visible while the next definition required review. A queued replacement was skipped and the third request completed. Invalid batches made no requests. Verified bacec282 with all 71 inventory tests, inventory check, matrix generation and check passing at 753/756.
- Reviewed the remaining service boundary (4ea48906, 89247705). TypeScript loads stored configs and calls connectAll in index.ts. Rust chat_tools.rs builds a registry per run and mounts only the listing. Discovery batch installation and dispatch are test-only. Never credit inert handlers as runnable tools. Next establish an owner-scoped handoff of approved descriptors to the real registry with fresh approval and collision checks before any registration.
- Native preflight `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (a1c705dd). The same 16 sources lack both mappings and reference entries, plus 53 changed sources (4d00b121). Separate `node tests/contract/run.mjs coverage` submitted as e96dea9b. The matrix embeds this log (80860e88), so a check after editing it reported stale HTML. Regenerate after each evidence update.
- The socket exclusion regression explicitly forbids broadcast credit for the two private events (0778d1fa). Closing both as broadcasts would conflict with the reviewed TypeScript contract. Leave them in the denominator. The real chat registry classifies only the listing as low risk (24d9cf1f). Any future approved descriptor handoff must preserve dangerous consent, recheck the owner and digest at call time and invalidate replaced definitions. The isolated handler panics on dispatch and cannot serve as a live adapter.
- Verified `node tests/contract/run.mjs coverage` exited 1 (e96dea9b). The saved section67-coverage.log lists 30 unmapped files, 148 changed sources, 41 invalid test claims and 108 invalid source reviews (3ee2bd27, cfc7144d). All 108 cite the same missing frozen report under source-review/1ca35bb8-14c8-4089-adb4-56a8cdbb9a65/report.json (912eb9a1). Recover and verify the original evidence or repeat the affected reviews before claiming coverage.
- Paused at 753/756. The binary assertions in tests/thread/node_recovery.rs and tests/binary_ws_messages.rs require chat.shutdown and resource.worker-changed to stay private (912eb9a1). A reviewed way to track verified exclusions separately is needed before reconciling those rows. Keep both visible and uncredited. The third row needs live UTCP registration and dispatch tests against the owner and consent checks described above. Neither replacement gate passed.

### Cycle 68 · Recheck the missing source evidence

- Rechecked the private event boundaries. TypeScript routes/chat.ts filters chat.shutdown from node history. Desktop shell.rs emits resource.worker-changed locally and useUICommands.ts handles it. Both have separate wsExclusions in binary-test-evidence.json. Keep both in the denominator. The TypeScript bridge checks registry.has before registering wrappers. Rust startup still reports a match without installing a callable tool.
- Strict OpenSpec validation for track-rust-gateway-progress, timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs, the section 66 inventory tests (71 passed) and node packages/gateway-rust/tooling/api-inventory.mjs --check passed (c72f1b53). Native preflight failed with 16 missing components and reference entries and 53 changed sources (node packages/gateway-rust/tooling/check-native.mjs --preflight, d81d781e).
- Audited all 193 registered reviews against tests/contract/coverage.json with the FNV calculation in tooling/source-review.mjs. All 108 missing-report entries still have review definitions. Seventeen registered sources differ from the ledger. The mutation for internal.sourcereview.agent-github-token-blocked targets a removed connection check. The legacy alias now delegates to the test action without returning credentials. See .jait/artifacts/matrix-recheck-review-audit.json. Do not apply a replacement report without validating its controls.

- Recovery after gateway interruption. Source review b59b7957, binary 2b2cd6fa and coverage 60b30983 ended without exit codes. No surviving processes or helper threads. Preserved original logs and used .jait/artifacts/matrix-recovery-*.log for reruns.
- RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_thread_routes --test binary_ws_messages --test binary_boot_services --no-fail-fast -- offline_node_history_import_resumes_shutdown_once desktop_worker_sharing_refresh_preserves_terminal_denial utcp_intake_through_the_binary_stays_offline passed all three tests. node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs passed the owner-scoped listing test (15900b27, b87df17b). These cover exclusions and offline intake, leaving live registration open.
- A local Bun probe with an injected service confirmed the legacy alias calls testConnection once for the owner and agent (3593f0b5). The source-review driver calls the removed createAgentGithubTokenTool factory. Only the GitHub mutation has a missing anchor (3ce3cf53). Next reconcile the driver and existing alias cases with credential-free behavior and validate the negative control before accepting any new report.

### Cycle 69 · Restore isolated execute wrapper checks

- node tests/contract/run.mjs coverage failed (cfce86ad). Counted 30 unmapped, 148 changed, 41 invalid test claims and 108 invalid reviews referencing the same missing report (6626491f, d2814a73). Native preflight remains separate at 16 missing and 53 changed (d81d781e).
- node tests/contract/run.mjs source-review failed (7146a62f, 47 passed and one failed). Both execute cases failed to import sshTargetParameter. The live terminal module exports it and core/execute.ts uses it directly. The isolated mock omitted it (ef190213). Strict OpenSpec validation passed (fbd48c2a).
- Added a distinct schema object to the mock and checked its identity and SSH argument forwarding with a synthetic target. No terminal or SSH connection was opened by the fixture. Bun dispatch against the two execute-wrapper vectors passed four forwarding calls and one rejection (40e27da6). Compared the JSON against HEAD and verified all 1376 original vectors remain intact (e6a659e0). Kept the command mutation unchanged. Binary and MCP regression 15900b27 covers the unchanged gateway from cycle 68.
- Reran node tests/contract/run.mjs source-review (b3e981fb). The wrapper failures cleared. The suite failed with 47 passed and one failed. Only sttPrompt differed in the four reported config cases (defaults, auto-openai, explicit-provider, context-inferred, 2405da00). No report applied. Next compare the speech transcription prompt against the TypeScript default and Rust configuration before updating any expected values. The obsolete GitHub driver still requires separate review.
- Reran node tests/contract/run.mjs coverage (715ab1ce). Failed with 30 unmapped, 148 changed, 41 invalid claims and 108 missing-report reviews. node packages/gateway-rust/tooling/matrix.mjs and its --check passed (fb388adb), 753/756. Paused with both private events excluded from broadcast credit and live owner-scoped UTCP registration still open. No replacement claim.

### Cycle 70 · Reverify archived project access

- Compared the live HTTPS map and the generated report. Both initially showed 0 of 1,297 green, including 39 red and 1,258 blue. The 753 of 756 counter is for interface test mappings.
- Reviewed the Rust project service change in c74d0d90f. The new exact active-root lookup leaves the archived listing membership predicate intact. An isolated Bun probe of the actual TypeScript ProjectService showed that both owner and member can list the archived row even though the member cannot open it (29410227).
- RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_project_membership -- project_membership_is_owner_managed_and_revocable passed (d7f9e4ab). The served Rust gateway keeps the archive out of the member's list and rejects member access. Renewed just this comparison's evidence after reviewing the changed source. Next reconcile the outdated TypeScript speech prompt in source review.

### Cycle 72 · Review the existing floor plan tools

- All four tool definitions are mounted in Rust. An isolated TypeScript status call with a blank root returns “A project is required” (5f70268e). The Rust binary uses the authorized session root for omitted and blank values and still denies another root. The command RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_floorplan passed those checks but reproduced an extra trailing newline when the bundled build moved generated guidance (5da211ba).
- Fixed the bundled helper to add a final line ending only when needed. The same binary suite passed all 18 tests (cbc5dfda), including user-authored notes, real scan and build, and the scoped tool lookup. Recorded the floorplan-tools.ts row as partial using its unchanged reference fingerprint. Full agent-facing scan and build comparisons remain open.
- The shipped TypeScript and Rust core dictation defaults contain the spelling hint. Updated 17 obsolete expected strings after verifying the default, explicit and blank behavior. Source review got past those cases and failed on the stale mobile push fixture (76353f1c). The failure exposed that Rust still retired devices on generic 400 and 404 responses. Reproduced the TypeScript retention rule in isolated vectors (50862b66). Next fix native retirement and rerun the source review.

### Cycle 73 · Keep mobile registrations on ordinary delivery errors

- The Rust regression reproduced deletion of all four fixture registrations for generic 400 and 404 failures and a confirmed stale token (b0c1e4b6). The TypeScript service only removes the original device, owner and token on a structured 404 that reports FCM UNREGISTERED.
- Rust now retains devices on unrelated failures and passes only the confirmed retirement signal out of the transport. Six library tests passed (468e4689), including exact removal, sanitized responses and rotation in flight. The owner-scoped mobile registration binary test passed (28e04385).
- The isolated TypeScript retirement vector now supplies the structured provider error. All 21 selected configuration and mobile cases passed (50862b66). The full source review reached an independent test fingerprint change in voice/service.test.ts (38b65c75). The live test file adds five declarations. Review those declarations and the existing coverage reports before refreshing its inventory. The GitHub alias review also remains open.

### Cycle 74 · Show the tests for private WebSocket events

- The current warm binary passed the private shutdown and desktop refresh cases plus both project activity checks (28e04385). Display the two private-event tests on their existing squares and in the search table. The mapped-interface count remains 753 of 756 and neither event receives green credit.
- Native preflight still fails on 16 missing components and reference entries and 53 changed sources (8d2baa67). Continue the source review and implement live UTCP registration and dispatch under the existing owner and consent checks.

### Cycles 75 and 76 · Review retained voice declarations and the GitHub alias

- The native preflight and contract coverage checks were run independently. Coverage failed on 30 unmapped files, 149 changed sources, 41 invalid test claims and 108 invalid source reviews (e2cc8294). The mobile push and voice TypeScript test files passed all 22 tests (7f373fe5).
- Compared the pinned voice test file with the live one and verified all seven existing declarations are byte-identical with unchanged imports (a74d38cf). The seven focused translated cases passed (f7c6bd9e). Kept existing review states and recorded five additions as pending, with no new verified declarations.
- Replaced the retired GitHub token fixture with the live factory's owner-scoped connection check. All 19 isolated cases passed (81faed1b). Full source review progressed past voice to source-test fingerprint drift in remote-executor.test.ts (e6b59d1e). Review those declarations before applying any source report.

### Cycle 77 · Verify the default floor plan root through both gateways

- The authenticated TypeScript tool API returned a floor plan for an omitted root and rejected a blank root (2652d9e5). The Rust binary used the authorized session root for both and denied a different root (cbc5dfda).
- Added its passing test to the existing direct tool execution mapping and recorded the bounded advantage in the matrix. The floor plan source review remains partial. Next verify the GitHub mutation control and reconcile the changed remote-executor declarations.

### Cycles 78 and 79 · Verify remote executor and terminal reference cases

- All 12 isolated remote executor cases passed (49ffb4f9). The existing case IDs now check live timeout and node selection directly. The original declaration claims remain pending. Ran both original TypeScript remote tests (36 passed, 96c17d8d).
- Reconciled the remote terminal declaration inventory against the added redaction declaration and the unchanged original test bodies. The translated lane passed all 11 retained cases (9af01ac4). Their existing Rust evidence is retained and the added redaction case is pending.
- Full source review passed all 48 Rust tests, including 1,376 reference cases and all 193 mutation controls (1d382fc0). Its report is .jait/artifacts/contracts/source-review-3271956d-91a7-461a-b5b7-7f45b020ae64/report.json. The strict application correctly rejected 17 drifted source rows (14d5f834, 0a1efdea). Contract coverage separately reported 30 unmapped files, 147 changed sources, 41 invalid claims and 108 invalid reviews (134119df).
- The remote terminal review exposed a native output redaction gap. Verified the gap against the old binary with a split synthetic token (04945210). The guarded implementation is awaiting the warm binary and library rerun. Next attach the verified source evidence to matching inventory rows after the refreshed review.

### Cycle 80 · Redact paired terminal output before publication

- The old binary sent the first fragment of the synthetic token before redaction (04945210). Added a bounded prefix filter shared by live paired terminal delivery, replay and command capture.
- Thirteen Rust library checks passed (bc6c1c9d). The broader paired operations binary reached the steering check and failed on 503 versus 409 for a running thread without a provider session. The standalone paired terminal redaction test passed for live output and replay (331c8931). Mapped that evidence to both terminal.output directions. Local PTYs need a separate port.

### Cycle 81 · Reattach fresh evidence to matching references

- The refreshed source review again passed all 48 Rust tests, including 1,376 reference cases and all 193 mutation controls (9ada80ac). Validated the unchanged-only report application with eight tooling tests (d870163f).
- Attached .jait/artifacts/contracts/source-review-39fc4006-d677-43df-8d65-e3e7e9e01026/report.json to exactly 176 matching source rows (d380304e). All 17 drifted rows, fingerprints and all test declarations stayed intact. The verifier still checks the entire report and mutation set.
- Native preflight remains blocked on 16 missing components and reference entries and 53 changed sources (28a6cdd1). A separate contract audit was started (b3982a68). The next runtime check is the paired steering conflict reproduced by the broader terminal binary.

### Cycle 82 · Return the paired steering conflict before dispatch

- The fresh reference report reduced invalid source reviews from 108 to two (b3982a68). Contract coverage still reports 30 unmapped files, 147 changed sources and 41 invalid test claims. The two remaining invalid reviews concern terminal output and the GitHub App tool.
- The TypeScript steer handler returned the expected 409 for a running paired thread without a provider session (a049a72f). Rust now checks that state before remote dispatch. The paired redaction case and local steering regression passed. The broad paired operations test advanced past the 409 case and stopped at a later activity checkpoint ID mismatch (cacae510).
- The two outstanding source reviews now exercise the changed terminal redactor and GitHub verification action. All 21 selected TypeScript cases passed (6ca63cce). Wait for the complete source report before updating those two inventory fingerprints.

### Cycle 83 · Resolve the remaining invalid reference evidence

- Compared the two pinned sources with d2fcbdc1a and reviewed the added redactor and verification action. All 21 selected TypeScript cases passed (6ca63cce). Full source review passed all 48 Rust tests, including 1,376 reference cases and 193 mutation controls (37fe1b7c).
- Renewed just the terminal output and agent GitHub tool fingerprints. Attached the new report to 178 matching records, leaving 15 source review records with drift untouched (3c748401). Other fingerprints and all declaration claims are preserved.
- Contract coverage now reports zero invalid source reviews, 30 unmapped files, 145 changed sources and 41 invalid test claims (fde232b9). Native preflight separately reports 16 missing components and reference entries and 53 changed sources (5bb646cc). The remaining test claims concern model-fetcher, screenshot and control-access reference reports.
- The paired steering check with no attached provider session passes the previously failing conflict assertion. The broader test still fails later on an activity checkpoint ID. Local steering and paired redaction regressions pass (cacae510). Next diagnose the checkpoint event and complete live UTCP registration and dispatch.

### Cycle 84 · Preserve paired assistant checkpoints across queued steering

- The saved Rust binary run reached the queued follow-up but published a different activity ID after the assistant had streamed a reply (cacae510). The TypeScript paired adapter turns a completion acknowledgment into a completion event, and the thread route finalizes the original checkpoint before it drains queued steering. Both TypeScript regressions and all 71 inventory tests passed (ce1b7126).
- Rust now finalizes the checkpoint in the same transaction that admits the follow-up. It verifies the current running turn before advancing and publishes the committed assistant activity before the queued user activity. The expanded binary case checks the original ID, the persisted final reply and a distinct checkpoint for the next turn. Verification uses `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_ws_remote_ops -- --test-threads=2` (007067ec).
- `bun run test:gateway:rust --preflight` failed (f7b10a12). Sixteen live sources lack both a component mapping and a reference entry, and 53 references changed. A separate `node tests/contract/run.mjs coverage` run is queued (ae8488f6). Its preceding run had 30 unmapped files, 145 changed sources, 41 invalid declaration claims and zero invalid source reviews (fde232b9).
- All 60 translated diagnostics passed (62705cd3). The three reviewed TypeScript test files still match their recorded fingerprints. The 41 claims require 55 variants in a successful report. `node tests/contract/run.mjs translated-report` is running (483f8eef) and holds the shared Rust queue. Once it finishes, verify the binary and audits, and renew only evidence backed by the fresh report. Owner-scoped live UTCP registration and dispatch remain open.

- The full translated report exited 1 (483f8eef). Of 4,383 cases, 4,230 passed, 44 failed and 109 were skipped. All 55 variants for the 41 claims passed and the report recorded unchanged inputs (62b55c27), but the gate requires overall success. Kept the claims and fingerprints intact. The separate coverage audit exited 1 on 30 unmapped files, 145 changed sources and 41 invalid claims, with zero invalid source reviews (ae8488f6).
- The paired WebSocket suite exited 101 (007067ec). Eight of ten passed. The paired test passed the new checkpoint and following-turn assertions before failing at restart, where current Rust retains the provider handle. The named-account title test separately failed because the start frame omitted the empty MCP server list. Compare and fix the Stop behavior for retained recovery handles first, then verify the isolated title session.

### Cycle 85 · Cancel paired recovery on Stop

- Rust's reviewed restart behavior retains the paired provider session ID and device. Both Stop paths now treat the saved handle as stale when it matches the interrupted thread's recovery row. They recheck the session, device and recovery record before dispatch and commit. Two TypeScript restart cases passed (c7e2c757).
- In a disposable in-memory TypeScript route comparison, the old stop response returned 200 and cleared a newer recovery record (c4beefec). The focused Rust binary case checks for 409 and preserves the replacement. It also checks cancellation while the device is offline and the agent grant when connected. The first build stopped before tests on a result type mismatch (8e077a4c). The corrected run is pending (aab486de).
- Native preflight separately failed on 16 missing reference and component mappings and 53 changed sources (2b21010a). The current contract coverage result remains 30 unmapped files, 145 changed sources, 41 invalid claims and zero invalid source reviews (ae8488f6). All 57 selected inventory regressions passed, and the matrix verified at 753 of 756 mappings (45827c47).
- Three TypeScript title tests passed (10b41dc4). The paired title path sends an empty MCP server list in TypeScript. Rust needs the same startup option and handling for streamed tokens and cleanup after a rename. Next verify the paired recovery binary before editing the title path.

- The corrected warm Rust binary passed (aab486de). It finalized each paired checkpoint, cleared offline recovery locally, enforced the connected device's agent grant and left the new recovery record and handle intact after a 409 response to the old Stop reply. The following Stop cleared the current recovery. Reviewed that binary case for the existing Stop route and added the verified comparison with TypeScript (c4beefec). Next verify the paired title session and resume the owner-scoped UTCP registration work.

### Cycle 86 · Isolate paired title sessions

- The paired title session now sends an empty MCP server list and uses the existing assistant text collector. A concurrent rename revokes the paired title turn. Cleanup still checks the owner, provider account, agent grant and original connection. The TypeScript title tests passed (10b41dc4), and the disposable TypeScript route comparison observed a paired prompt after the rename followed by cleanup (e511932b).
- The full Rust paired WebSocket suite passed all ten tests with the nightly warm runner (9e08edbf). The title fixture covered both normal streamed naming and the rename during startup. The existing API fallback can still be considered after a rename. The new comparison covers the skipped paired prompt and successful cleanup. The first Rust unit filter selected zero tests (de7d3b93). The corrected title-turn filter passed all three unit tests (6b629c1d).
- The last native preflight failed on 16 missing mappings and 53 changed sources (2b21010a). The separate coverage audit failed on 30 unmapped files, 145 changed sources and 41 invalid claims (ae8488f6). Next verify the title unit results and continue the owner-scoped registration and dispatch work for saved external tool manuals.

### Cycle 87 · Reconcile the saved tool approval route count

- The expanded inventory suite initially failed on the exact total of 533 routes (71c82e98). The reviewed comparison changed only the consent source in the scanner input. It found four additions and no removals (4cbf7150). All four were the existing saved tool approval GET, POST and DELETE collection routes and the DELETE route for one tool. Updated the expected total to 537 and retained each method and path check.
- All 83 inventory tests passed (b14f6f57). Five TypeScript consent tests passed with `bun run test packages/gateway/src/routes/consent-tool-approvals.test.ts` (65656720). The warm Rust binary passed `state_trust_and_consent_routes_are_owned_through_the_binary` (1346ff0e).
- The matrix remains at 753 of 756 mapped interfaces and six green squares. Native preflight still has 16 missing components and reference entries and 53 changed sources (2b21010a). The separate coverage audit found 30 unmapped files, 145 changed sources, 41 invalid claims and zero invalid source reviews (ae8488f6).
- The three TypeScript UTCP integration cases for approved discovery and invocation, changed definitions and owner isolation passed (24d76e69). Next put reviewed manuals into the live Rust registry for the authenticated owner, using the existing definition validation and dispatch consent checks. The two private WebSocket events retain their exclusion evidence.

### Cycle 88 · Activate one approved local UTCP tool

- Strict OpenSpec validation passed (61ed00aa). `bun run test packages/gateway/src/tools/utcp-bridge.test.ts -t 'discovers, reviews, invokes|rejects changed definitions|does not allow another user'` passed all three selected TypeScript cases (97376ea2). The gateway creates owner-scoped tools after digest approval, reopens before each call and unregisters a changed catalog before dispatch.
- The first real TypeScript client probe found that the saved digest differs from the raw JSON hash (39415955). TypeScript prefixes the tool name and defaults outputs and tags (3fbdb61c). Both raw name forms produced the same approved descriptor and invoked the local listener through the real client. Match that normalization in the native activation path while preserving the existing review-only fixtures.
- The isolated activation mode uses one approved manual and a parameterless GET on the selected loopback socket. It registers the tool only for the owner and requires individual consent before revalidation and dispatch. The initial warm Rust run passed 35 library and two binary checks (db9c5711). The first loopback assertion missed the Settings link attached by the registry (302b9184). With the corrected response expectation, both loopback tests passed (7b164281), including prior review behavior, owner and MCP denial, individual approval, definition drift, disabling during consent and rejection of a different socket.
- The regenerated inventory and matrix checks and all 87 inventory tests passed (d4004548). The matrix shows 753 of 756 mapped interfaces and five green squares. The tool catalog edit invalidated a floor plan comparison fingerprint. Reviewed the exact previous bytes and confirmed that the TypeScript and POST execution paths match the prior comparison (e4c37cc4). Rerun the floor plan binary case before restoring that credit.
- `bun run test:gateway:rust --preflight` exited 1 on 16 missing components and reference entries and 53 changed sources (fe14ed68). `node tests/contract/run.mjs coverage` separately exited 1 on 30 unmapped files, 145 changed sources and 41 invalid claims, with zero invalid source reviews (559a83f8). The audit counted 1,043 verified declarations and 3,494 pending requirements. Authenticated OpenAPI, owner vault integration during discovery and the two private WebSocket exclusions remain open.

- Strict OpenSpec validation and syntax checks passed after normalizing names and default fields (11e9e610). `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_boot_services --test binary_tool_policy --test binary_floorplan --no-fail-fast -- utcp_intake tool_discovery_respects_visibility_over_http_and_mcp floorplan_lookup_uses_the_authorized_session_root` passed four binary cases (9b287bd8). `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` passed both cases on that build (4618c7d7). The binary accepted the TypeScript approval for both raw name forms, honored the saved disabled-tool setting and revoked the tool when definitions changed. All 16 TypeScript UTCP tests passed (80029715).
- Restored the existing floor plan comparison using the passing binary case and the reviewed change to GET tool discovery (e4c37cc4, d39964a2). The locally approved UTCP slice leaves the service mapping open. Next compare the bounded OpenAPI conversion with the actual TypeScript client, while keeping the owner-vault, authenticated OpenAPI and private event work open.

### Cycle 89 · Activate an approved loopback OpenAPI GET

- The real TypeScript client converted the one-operation OpenAPI fixture, matched the approved wire digest and invoked the local GET (1b8dc2ee). The digest uses the serialized descriptor. The first probe compared SDK-only undefined fields directly (98a64219), then the corrected probe matched the wire shape and request sequence.
- The previous Rust binary declined activation for the same approved OpenAPI fixture (79821f6b). Strict OpenSpec validation passed (4e6e1eb1), and the subsequent scoped diff and format checks passed (fc72aab6). The new conversion admits the canonical document only on the exact literal loopback socket chosen for activation. Review-only conversion retains its existing public HTTPS scope. The model still needs the owner's individual approval, and execution reopens the document before contacting the operation.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` (75c58da0). It passed 35 library cases and three binary cases. `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` passed all three cases on the rebuilt gateway (76d10d20). The owner approved and ran the selected GET. A changed definition withdrew the tool before dispatch. A different server socket was rejected before opening a connection to it.
- `bun run test:gateway:rust --preflight` separately failed on 16 missing components and reference entries and 53 changed sources (fac11148). `node tests/contract/run.mjs coverage` exited 1 on 30 unmapped files, 145 changed sources and 41 invalid test claims, with zero invalid source reviews (8c2ffb6c). The audit counted 1,043 verified declarations and 3,494 pending requirements.
- All 87 inventory tests and the matrix checks passed at 753 of 756 mapped interfaces and six green squares (34c22478). Next compare Rust's offline owner vault check with TypeScript's authenticated local OpenAPI discovery. The full configured-connections service and both private WebSocket exclusions stay open.

### Cycle 90 · Review vault-backed local OpenAPI discovery

- The TypeScript vault header case passed (8bb62778). The real TypeScript startup and dispatch probe opened the manual with the owner's stored key, left the registry empty before approval, matched the serialized definition with its auth placeholder, and redacted the synthetic key echoed by the approved GET (cc165d30). The previous Rust binary could not complete the matching authenticated local review (0ecd5b3b).
- Strict OpenSpec validation passed (bd4be213). The Rust local review reads only the stored owner's exact mapped key and binds discovery to the selected socket. The approved descriptor retains the auth placeholder and excludes the key header from inputs. This scope leaves authenticated dispatch open.
- All 87 inventory tests and the inventory check passed (aa9a6a80). `bun run test:gateway:rust --preflight` separately failed on 16 missing components and reference entries and 53 changed sources (8dd6f3b5). `node tests/contract/run.mjs coverage` separately failed on 30 unmapped files, 145 changed sources and 41 invalid test claims, with zero invalid source reviews (7559d2ab). The audit counted 1,043 verified declarations and 3,494 pending requirements.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` (7872dd1c). The warm run passed 35 library and three binary cases. `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` passed all four cases against that binary (a1a73f05). The exact owner key authenticated only the selected manual request. An unavailable exact key caused no request or prompt, a changed definition required review, a replaced row withheld the result and the other socket received no connection. The configured service and both private WebSocket exclusions remain open.
- The matrix check and live comparison preserved 753 of 756 mapped interfaces and six green squares (b9523b31). Verified the inputs for all six existing comparisons (5330e702). Next activate authenticated dispatch for a single approved GET and check owner consent, key rotation and result redaction.

### Cycle 91 · Dispatch one approved vault-backed OpenAPI GET

- The TypeScript reference probe reread the rotated owner key for approved discovery and dispatch, redacted the echoed key in a nested result and sent no HTTP request when the owner key was removed (77fba82c). The previous Rust binary could review the manual but could not register its authenticated tool (ed568c75).
- Strict OpenSpec validation and scoped syntax and format checks passed (6d180f97, e7fdd598). The Rust path checks the owner and individual consent, reloads the stored key for each approved call, revalidates the saved row and compares the fresh definition digest before dispatch. Response text and data are produced from the redacted value.
- All 87 inventory tests and the inventory check passed (91e414d3). `bun run test:gateway:rust --preflight` separately failed on 16 missing components and reference entries and 53 changed sources (d5263fab). `node tests/contract/run.mjs coverage` separately failed on 30 unmapped files, 145 changed sources and 41 invalid test claims, with zero invalid source reviews (49a09711). It counted 1,043 verified declarations and 3,494 pending requirements.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` (f83875f9). The warm run passed 35 library and three binary cases. The initial black-box attempts exposed two fixture errors. The test read parameters from the summary-only HTTP list (b850a73c) and sent a JSON content type with an empty DELETE request (1eb38db4). It now checks the schema with `tools.search` and sends a bodyless request to delete the synthetic key.
- `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` passed all five cases against the rebuilt binary (7664c7ea). Only the owner could discover and request the tool. A rejection and a missing key each produced zero requests. An individual approval used the rotated key for both discovery and dispatch. The gateway redacted a nested value, withheld a response whose field name matched the key, and removed the tool when discovery returned a changed definition.
- Regenerated and checked the matrix after verifying the binary, then matched the live HTML at **753 of 756** mapped interfaces and **six of 1,297** green squares (af52db0c). This locally selected call leaves the configured service and both private WebSocket exclusions open. Next verify enabled manuals in saved order and isolate discovery failures across several explicitly selected approvals. The TypeScript startup reference covered order, disabled entries, failure isolation and owner credentials (c9aa024b).


### Cycle 92 · Activate multiple approved local UTCP manuals

- TypeScript connects enabled manuals in saved order, isolates failures, obtains keys for the saved owner and registers only matching approvals (c9aa024b, ad2ba06a). Strict OpenSpec validation passed (4bfd2a19). The previous Rust binary passed the existing single-manual cases but made zero requests for the approved batch (e346e3cc).
- The local activation selector now accepts up to eight explicitly selected approvals for one owner. It validates each literal loopback URL and saved digest, uses the saved order and publishes each approved tool under its own name with the existing discovery and individual consent checks. Scoped Rust formatting, test syntax and diff checks passed (37e6a240).
- `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,ws-upgrade-inventory,matrix-map,client-inventory,services-inventory,ws-inventory,routes-inventory}.test.mjs` passed 83 cases. `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (7cffccf3), and all four inventory-result evidence tests passed separately with `node --test packages/gateway-rust/tooling/inventory-results.test.mjs` (716b46c5).
- `bun run test:gateway:rust --preflight` separately failed on 16 missing components and reference entries and 53 changed sources (42373b67). `node tests/contract/run.mjs coverage` separately failed on 30 unmapped files, 145 changed sources and 41 invalid test claims (4e74ad96). Of those, 35 referenced an absent report and six lacked a passing TypeScript-backend report. No source review claims were invalid. It counted 1,043 verified declarations and 3,494 pending requirements.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --test binary_floorplan --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp floorplan_lookup_uses_the_authorized_session_root` followed by `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (929e3c6b). The warm build passed 35 library and four binary cases. The separate Node suite passed all six cases against the rebuilt binary. The gateway attempted the three eligible manuals in saved order, continued after the first failed, withheld disabled and unselected manuals and rejected malformed batches before discovery. Both tools were visible to the owner and hidden from another user and the settings-free MCP client. An individual rejection sent no request. Disabling one saved manual withdrew its tool while the other stayed available. The configured service and both private WebSocket exclusions remain open.
- The floor plan binary check passed in 929e3c6b. Reversing the two tool-list changes reproduced the reviewed mount fingerprint (ad2ba06a). Renewed that file and the binary receipt for the floor plan comparison after verifying every other comparison input. Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` (c3918ce2). It has 753 of 756 mapped interfaces and six of 1,297 green squares. Next compare how TypeScript advertises and revokes several GET tools from one approved manual.

### Cycle 93 · Activate every approved GET in one local UTCP manual

- The real TypeScript client discovered both tools, matched the full approval digest, dispatched the selected GET for the owner and withdrew both tools after a sibling definition changed (cbd4279b). The previous Rust binary declined activation for the same two-descriptor shape in `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` (92cc0202). Strict OpenSpec validation passed (a6e7fe28).
- Rust now validates every descriptor before publishing the group and keeps the approved snapshot, dispatch lock and revocation together for the entire manual. Per-tool definitions and endpoints remain separate. The focused format, diff and fixture syntax checks passed (ab8de590).
- All 87 inventory tests and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (b993e65c). `bun run test:gateway:rust --preflight` separately failed on 16 missing components and reference entries and 53 changed sources (1306d30a). `node tests/contract/run.mjs coverage` separately failed with 30 unmapped files, 145 changed sources, 41 invalid test claims and zero invalid source reviews (964eeec8). It counted 1,043 verified declarations and 3,494 pending requirements.
- Submitted `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` and `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs` with before-and-after input fingerprints (85c3e5ae). The warm build passed 35 library and three binary cases. All seven black-box cases passed on the rebuilt gateway. The owner could discover both group members through tool search and the HTTP catalog. Another user and an MCP client without settings access could see neither. A rejected call made no request. Approval fetched the manual and called only the selected operation. Changing the other tool withdrew both, left the approval file unchanged and sent no operation request. A manual spanning two sockets published neither tool and never contacted the other socket.
- Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` after the binary verification (0a5a949a). The matrix records 753 of 756 mapped interfaces and six of 1,297 green squares. The full configured-connection service and two private WebSocket exclusions remain open. Next compare the startup of enabled approved rows directly from saved configuration, with the network and owner checks kept in place.

### Cycle 94 · Restore approved public UTCP manuals at startup

- Reviewed the TypeScript loader and real startup path. The focused Vitest run passed its saved-approval reconnection (c203bb00). A separate saved-file fixture using the TypeScript manager verified enabled order, a failed connection before another owner's successful connection, and discovery with zero registered tools for an unapproved row (f88116e9). The direct `bun test` invocation had reached teardown but its Vitest compatibility layer lacks `vi.unstubAllEnvs` (10c02e2a). Strict OpenSpec validation passed (75409c40).
- Rust now selects up to eight eligible credential-free HTTPS rows with saved approval and checks each owner and current configuration before discovery. It validates every DNS answer before connecting. For approved calls, manual discovery and the selected same-origin GET use the same validated client. The startup and dispatch code retains individual consent and whole-manual revalidation. Scoped formatting, fixture syntax and diff checks passed (e148bb08).
- All 87 inventory tests and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (53a6b30e). Native `bun run test:gateway:rust --preflight` failed separately with 16 missing native component mappings, the same 16 entries missing from the reference inventory, and 53 changed references (5f8f0e26). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 30 unmapped files, 145 changed sources and 41 invalid test claims (9b6c85ee). It found zero invalid source reviews, 1,043 verified declarations and 3,494 pending requirements.
- The previous-binary comparison, warm build and black-box checks share one tracked execution (6769adb6). It runs `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` and `node --test packages/gateway-rust/tooling/utcp-mcp.test.mjs`. The old binary reported no activation result for the ineligible destination. The rebuilt binary passed 37 Rust library tests, three Rust binary tests and all eight cases in the Node black-box suite. The startup case confirmed that an approved saved HTTPS manual with a local destination produces an owner-visible discovery error and registers zero tools. The other cases covered owner and MCP visibility, local dispatch, vault keys and revocation. Test inputs matched the recorded fingerprints throughout the run.
- Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` (535bd51a, 4ac889ce). It remains at 753 of 756 mapped interfaces and six of 1,297 green squares. The configured service remains open. Next match TypeScript's discovery of enabled manuals before tool approval within the existing public destination and owner policy. Additional transports, vault-backed startup and the eight-manual startup limit still differ from TypeScript. The two private WebSocket candidates retain their separate exclusion evidence.
- `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` passed all nine black-box cases with zero skips (f4167d3f). The same warm gateway connected over TLS to the isolated fixture with no default route. A failed manual preceded the approved manual. Disabled and unapproved rows sent zero requests. Only the saved owner saw the tool, a rejection sent zero requests, and individual approval reopened the definition before dispatch. A changed definition withdrew the tool before another operation request. The stored approval remained intact. The host denied a user-created network namespace (87247a28); the test used the disposable container confirmed in ae6d4923. The TypeScript digest fixtures passed again (114b8f48). Strict OpenSpec validation and the regenerated matrix passed (783dafe0).

### Cycle 95 · Discover public UTCP manuals before tool approval

- TypeScript startup loads the saved rows and calls `connectAll`. A successful discovery without an approval records a connected review state with zero registered tools (f88116e9). Strict OpenSpec validation passed (a2f6eab6). The previous warm binary reproduced the gap over isolated HTTPS (7fb98648). The enabled manual remained disconnected. Six cases passed, and the changed subtest and its two parents reported failure.
- Rust now routes eligible public HTTPS rows with an absent digest through the existing startup discovery and review state. Malformed digests stay ineligible. An additional bounded set of eight discovery slots preserves the existing eight approved or explicitly selected slots. The startup task keeps saved order. Scoped formatting and fixture syntax checks passed (1cd9f592).
- The rebuilt gateway passed 37 library cases and three binary cases with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp`. All nine isolated black-box cases passed without skips with `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (3b31f37e). Exact requests followed the saved order and the disabled row received none. The enabled unapproved manual connected with review required and zero registered tools. Dispatch stayed unavailable. The later approved tool remained visible only to the owner and still required individual consent. The six warm test inputs matched their recorded fingerprints before and after the isolated run.
- All 87 inventory tests and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (df2b6e3d). Native preflight with `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 (7fa4aaba). It found 16 missing native component mappings and reference entries and 53 changed references. Separately, the most recent `node tests/contract/run.mjs coverage` audit exited 1 on 30 unmapped files, 145 changed sources and 41 invalid test claims (9b6c85ee). The live TypeScript inputs and coverage ledgers were outside this narrow implementation.
- Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check`. The current result is 753 of 756 mapped interfaces and six of 1,297 green squares. The configured service still needs a review of automatic public HTTPS startup with the saved owner's vault-backed credential and remaining transports. The two private WebSocket exclusions retain their separate evidence.

### Cycle 96 · Restore an approved vault-backed HTTPS manual at startup

- TypeScript starts saved manuals under their saved owners and uses a noninteractive vault lookup. Four targeted TypeScript UTCP integration cases passed using `node_modules/.bin/vitest run packages/gateway/src/tools/utcp-bridge.test.ts -t 'discovers, reviews, invokes, and reconnects|does not allow another user|uses vault auth|blocks a public hostname'` (a4203791). Strict OpenSpec validation passed (83d02747). The prior warm binary left all three saved vault rows disconnected. The isolated suite passed seven cases and reported three failures, including the new subtest and its two parents (c112b1cd).
- The public startup selector accepts the existing vault-backed header template for a saved approval. Discovery and dispatch use the validated HTTPS origin. The OpenAPI converter requires that origin for the authenticated operation. A call reuses the owner lookup, approval recheck, individual consent and result redaction. Scoped formatting, fixture syntax, strict OpenSpec and diff checks passed (23c6fcef).
- The rebuilt gateway passed 37 Rust library tests, three Rust binary tests and all ten isolated HTTPS cases with zero skips (ec278c95). The commands were `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` and `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh`. The binary used the saved owner's key and withheld access from the other owner and an MCP client without settings access. A missing owner key and a different operation origin each produced a safe error. Neither an unapproved call nor a consent rejection reached the operation. An individually approved call used the rotated owner key and redacted its echoed value. Changing the definition withdrew the tool before another operation request. The saved row stayed intact. The ten recorded input fingerprints matched before and after the run.
- All 87 inventory tests, `node packages/gateway-rust/tooling/api-inventory.mjs --check` and the matrix check passed (ce28dba5). Native preflight with `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 16 missing native component mappings and reference entries and 53 changed sources (062c89c3). The separate `node tests/contract/run.mjs coverage` audit exited 1 (bbb0941a). It found 30 unmapped files, 145 changed source fingerprints and 41 invalid test claims with zero invalid source reviews. It reported 1,043 verified declarations and 3,494 pending requirements. Of the 41 invalid claims, 35 point to the missing frozen report and six lack passing TypeScript backend evidence.
- Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check`. The two private socket candidates retain their exclusion evidence. Next verify enabled public vault-backed manuals before approval. Other transports and the bounded startup batch still differ from TypeScript.

### Cycle 97 · Discover public vault-backed UTCP manuals before approval

- TypeScript startup loads the saved file, then calls `connectAll()` without an interactive context. The expanded `timeout 20s bun packages/gateway-rust/tooling/verify-utcp-discovery.mjs` check passed. It verified that startup looked up the saved owner's key, redacted the key and returned a pending digest with zero registered tools (dbb5cdf5). Strict OpenSpec validation passed (2ae14377). The previous warm binary left the new enabled vault-backed row disconnected while restoring the approved row. The HTTPS suite reported seven passes and three failures, including the changed subtest and its two parents (8d4e08bd).
- Public startup now selects the supported vault-backed template without an approval digest. It uses the existing discovery allowance and owner lookup with no prompt. The saved row recheck, validated HTTPS origin and definition comparison still apply. The explicit local vault path requires a saved approval. Scoped stable rustfmt, Node syntax, strict OpenSpec and diff checks passed (d5c90f6d).
- The rebuilt gateway passed 37 Rust library tests, five Rust binary tests and ten isolated HTTPS cases with zero skips (31aaf011). The commands were `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --test binary_ws_messages --test binary_thread_routes --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp desktop_worker_sharing_refresh_preserves_terminal_denial offline_node_history_import_resumes_shutdown_once`, then `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh`. The enabled and unapproved manual connected with zero registered tools, and the disabled row received no request. The approved sibling still required individual consent for its call. The private event tests verified recovery, replay hydration and desktop notification exclusion. All 13 recorded input fingerprints matched before and after the isolated HTTPS run.
- All 87 inventory tests passed (65bfcf06, 7d64cd48). Native preflight via `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 on 16 missing components and reference entries and 53 changed references (3a9660e5). The separate `node tests/contract/run.mjs coverage` audit exited 1 on 30 unmapped files, 145 changed source fingerprints and 41 invalid test claims (bbb0941a). All 55 translated variants pass in older successful reports. Their shared Rust assertion source has drifted and the closest passing report has 251 changed or removed inputs (f851b0bd). Retained the existing claims and fingerprints pending compatible evidence.
- The inventory now records the Rust composition point and leaves configured startup open. Strict OpenSpec validation passed (722ca2b0). Regenerated and checked the inventory and matrix (3d260c71), and reran 48 inventory and matrix regressions on the composed service reference (45557926). The served HTTPS page matched the generated file with 36 red, 1,255 blue and six green squares (907618c6). The inventory retains all 756 interface entries, with 753 mapped. Next compare a saved OpenAPI GET with a declared query input against TypeScript. Authentication variants and startup limits also need review.

### Cycle 98 · Activate a public OpenAPI GET with one query string

- The real TypeScript client discovered one required string named `term`, produced the reviewed input schema and sent the literal value as one decoded query pair after re-opening the manual (52cae58a). The previous Rust binary returned a discovery error for the same query shape. The isolated suite reported eight passes and three failures, including the new subtest and its two parents (fb5eb12b). Strict OpenSpec validation passed (441db465).
- Rust now derives the input schema for one credential-free public HTTPS query parameter. It encodes the supplied string on the reviewed origin and rejects missing, extra, non-string and oversize inputs. The final Rust formatting, Node fixture syntax, strict OpenSpec and diff checks passed (d6800944).
- The first warm run (b0eb8742) ran `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp`. It passed 36 library tests and three binary tests. The new schema assertion panicked because the manual fixture omitted the name required by `tool_definition`. The HTTPS suite did not run. Added the saved manual name to the fixture and verified formatting and syntax (7259a040). The focused retry (9d99cc32) passed 37 library and three binary tests, then all 11 cases with zero skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh`. The binary refused invalid inputs and unapproved calls before sending an operation, encoded the value as the exact reviewed query pair, and withdrew the tool after a schema change. All 11 recorded inputs matched before and after the isolated run.
- Native preflight remains at 16 missing components and reference entries and 53 changed references (79d2a9d1). Contract coverage initially found 41 invalid test claims (bbb0941a). `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node tests/contract/run.mjs internal` passed all 2,025 cases on stable inputs (33a9f3ba). Verified current assertion-source fingerprints and all 49 variants behind the 35 missing-report claims (cc8ff26c). Reattached those report paths (dde02445). After the repair, `node tests/contract/run.mjs coverage` accepted 1,078 declarations and still exited 1 (c8be81a7). It found 30 unmapped files, 145 changed source fingerprints, six invalid control-access claims and 3,494 pending requirements. The six claims need separate passing reference evidence.
- Ran `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map}.test.mjs` with all 69 cases passing. The inventory check passed. Regenerated and checked the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` at 753 of 756 mapped interfaces and six of 1,297 green squares. The next TypeScript probe registered two OpenAPI GETs through `connectAll()` under one approval and confirmed that reordering paths preserved the digest (3f9c471b). Rust still accepts a single OpenAPI operation. The two private socket tests retain exclusion evidence. The configured UTCP service remains open for multiple operations, other request and authentication shapes and startup limits.

### Cycle 99 · Restore an approved public OpenAPI manual with multiple GETs

- The real TypeScript client discovered two OpenAPI GETs and registered both through `connectAll()` under one approval. Reordering the paths left the approval valid (3f9c471b). Strict OpenSpec validation passed (7085bb7e). The previous binary reported a discovery error and zero tools for the new batch. The isolated suite reported nine passes and three failures, including the batch subtest and its two parents (175a7688).
- The public credential-free converter now shares the existing limit of 1,000 tools and validates each operation before returning the group. It rejects duplicate operation IDs and unsupported operations. The existing active manual applies owner and origin checks, individual consent and whole-manual revocation. Scoped Rust formatting and diff checks passed (da375448).
- The rebuilt gateway passed 38 Rust library and three Rust binary tests with `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp`. All 12 isolated tests passed with zero skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (f6e8cf58). Both tools were visible only to the owner. The binary retained approval after the paths were reordered and sent just the individually approved operation. A changed sibling caused both tools to withdraw before dispatch. The approval file stayed intact and all 11 recorded inputs matched before and after the isolated run.
- The six control-access variants have exact Rust assertion registrations. Their linked translated report succeeded and omits all six IDs (7ad27f6c). `./node_modules/.bin/vitest run packages/gateway/src/security/control-access.test.ts` passed all 11 original TypeScript tests (52a3720e). The coverage gate needs a successful report with the six exact translated IDs. Native preflight still reports 16 missing components and reference entries and 53 changed references (3cbf400c). The separate coverage audit still reports 30 unmapped files, 145 changed source fingerprints and six invalid test claims (c8be81a7).
- Passed all 69 cases in `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map}.test.mjs` and passed the inventory check. Regenerated and checked the matrix at 753 of 756 mapped interfaces and six of 1,297 green squares with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check`. Next obtain matching report evidence for the six control-access variants using the existing Rust assertions, then continue with the remaining configured-service shapes. The two private socket exclusions and the configured startup service remain open under their reviewed rules.

### Cycle 100 · Restore TypeScript reference evidence for control access

- Compared the six current declarations with their existing Rust assertions (3ba155ce, 3337b46b). The cases cover anonymous and foreign terminal writes, an owner's terminal input, socket control ownership, anonymous preview and filesystem denial, and mobile consent ownership. All 11 original TypeScript tests passed (52a3720e). The previous report lacks the six matching IDs.
- Strict OpenSpec validation passed (0edb76f0). Registered the six existing Rust assertions and TypeScript fixture in `tests/contract/vectors/control-access-reference.json` (97f7e752). `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node tests/contract/run.mjs internal` passed all 2,037 required cases on stable inputs (3ee55f8a). The current checkout matches all 2,150 report fingerprints, and every exact Rust assertion ID passed. Updated the six report links in the coverage ledger (e97d31f5).
- The separate `node tests/contract/run.mjs coverage` audit accepted 1,084 declarations, up from 1,078. It reported zero invalid test claims and zero invalid source reviews. It exited 1 with 30 unmapped files, 145 changed source fingerprints and 3,494 pending requirements (e97d31f5). Native preflight via `node packages/gateway-rust/tooling/check-native.mjs --preflight` separately exited 1 on 16 missing components and reference entries and 53 changed references (72ad3a4b).
- A TypeScript startup probe retained the same approval digest and empty input schema when an OpenAPI GET omitted its parameter list (38356afd). The Rust converter currently requires the field. This is the next configured startup behavior to verify. The matrix remains at 753 of 756 mapped interfaces and six of 1,297 green squares.
- Regenerated the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and checked it with `node packages/gateway-rust/tooling/matrix.mjs --check`. The generated HTML matched the live page (171a028d). The two private socket exclusions and configured startup service remain open.

### Cycle 101 · Preserve approval when OpenAPI omits an empty parameter list

- The real TypeScript client preserved the approval digest and empty input schema when a GET omitted `parameters` (38356afd). Strict OpenSpec validation passed (14b7a19a). The previous gateway returned UTCP discovery failed and registered zero tools for the approved mixed batch. The isolated suite passed nine cases and failed the batch plus its two parents (ad0cc066).
- Rust now defaults the absent operation field to an empty list. The Rust regression compares the approved digest, rejects an explicit null and verifies that vault-backed conversion requires its reviewed header parameter. The HTTPS regression omits the field from a different operation on revalidation and retains the sibling revocation check. Formatting, Node syntax and diff checks passed (99cbffc4).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 on 16 missing components, 16 corresponding missing references and 53 changed references (6777b3b8). The separate coverage audit from Cycle 100 accepted 1,084 declarations and identified 30 unmapped files, 145 changed source fingerprints and 3,494 pending requirements. This cycle has changed Rust source and its test fixture.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 38 library and three binary tests. All 12 isolated tests passed with no skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (11e9d6d5). The rebuilt gateway accepted the saved approval at startup and after moving the omission to the other operation. It dispatched the individually approved GET and withdrew both tools after a sibling definition changed. All 13 recorded inputs stayed stable.
- All 16 TypeScript UTCP integration tests passed with `./node_modules/.bin/vitest run packages/gateway/src/tools/utcp-bridge.test.ts` (86d52a26). The real TypeScript client kept the approval when a GET explicitly supplied `parameters: null` (db754e7d). The same rebuilt Rust binary reported a discovery error, left the approval file intact, exposed zero tools and sent no operation request for the malformed batch. All 12 isolated tests passed again with that check (8f5a4951).
- The API inventory check and all 69 tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map}.test.mjs` (cd4a2952). Matrix generation and `--check` passed at 753 of 756 mapped interfaces and six of 1,297 green squares. The two private socket exclusions retain their binary evidence. The configured service remains open. Next verify one optional query string. The TypeScript client sent no query pair for an omitted value and encoded one exact pair for a supplied value (db754e7d).

### Cycle 102 · Activate a public OpenAPI GET with an optional query string

- The real TypeScript client produced the same descriptor and approval for an omitted required flag and `required: false`. Its calls omitted the query pair for an absent value and sent one pair for an empty or supplied string. A change to `required: true` withdrew approval (5a0cb7ba). Strict OpenSpec validation passed (5e7292b9).
- The previous gateway passed the existing required query case and returned a discovery error with zero tools for the optional one (af8fca2d). The converter now keeps the optional schema in the approved descriptor. Dispatch accepts an absent optional argument or a supplied declared string within the existing URL limit.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 16 missing components, 16 corresponding missing references and 53 changed references (86613049). The separate `node tests/contract/run.mjs coverage` audit accepted 1,084 declarations and exited 1 with 30 unmapped files, 145 changed source fingerprints and 3,494 pending requirements (9609bc77).
- The warm command `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 38 library and three binary tests. All 13 tests passed with no skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (05cd85c9). The optional and required cases passed through the same consent flow. Invalid inputs sent no requests, and a schema change withdrew the tool before dispatch. All 13 inputs matched before and after the isolated test.
- The API inventory check and all 69 tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map}.test.mjs` (86613049). Regenerated and checked at 753 of 756 mapped interfaces and six of 1,297 green squares with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check`. Next verify an approved one-tool JSON manual with vault-backed HTTPS. The real TypeScript client restored the saved approval, scoped lookup to the saved owner, kept the credential placeholder in the descriptor and redacted the invoked result (c6f4e24b). The Rust authenticated discovery path currently uses the OpenAPI converter.

### Cycle 103 · Restore a vault-backed HTTPS JSON manual

- The real TypeScript client restored the saved approval for one vault-backed JSON GET. It looked up the saved owner's key, preserved a placeholder in the reviewed descriptor and redacted the echoed key (c6f4e24b, 6623bb4b). Strict OpenSpec validation passed (4850f09f).
- The previous Rust gateway restored the vault-backed OpenAPI manual and returned a discovery error for the pending and approved JSON rows. Eleven cases passed, and the JSON case and its two parents failed (3c7d6e92).
- Authenticated JSON discovery now accepts one normalized parameterless public HTTPS GET at a distinct URL on the reviewed origin. It attaches the saved vault placeholder after the descriptor passes validation. Owner isolation, individual consent, key rotation and definition revalidation use the existing dispatch path. Formatting, syntax and diff checks passed (8f997462).
- The warm command `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 39 library and three binary tests. All 14 tests passed without skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (2a1d4546). The gateway discovered the pending JSON manual without exposing a tool, restored the approved one only to its owner, reloaded a rotated key, redacted the result and revoked the tool before a changed call. An operation on another origin was rejected. All 17 recorded inputs stayed stable.
- All 16 TypeScript UTCP integration tests passed with `./node_modules/.bin/vitest run --no-cache packages/gateway/src/tools/utcp-bridge.test.ts`. The API inventory check and all 69 tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map}.test.mjs` (10bb3a08).
- Added a partial native review for `utcp-bridge.ts` and a pending reference entry for its live TypeScript source (9eb5ee4a). `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (f6f6a5ca). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (25af323e). The newly recorded source counts as one pending review. All 19 native progress tests passed with `node --test packages/gateway-rust/tooling/progress.test.mjs` (0cd6e072).
- Regenerated and checked the matrix at 753 of 756 mapped interfaces and six of 1,297 green squares with `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check`. Both private WebSocket exclusions retain their evidence. Next verify a saved custom API-key header on the same origin. The TypeScript client sent the named header for discovery and invocation, retained the placeholder and redacted the echoed key (0c126eff). Rust currently uses the default header name for authenticated requests.

### Cycle 104 · Restore a saved custom API-key header

- The real TypeScript client sent `X-Service-Key` for JSON and OpenAPI discovery and calls, kept the saved header spelling and vault placeholder in the reviewed definition, and redacted the echoed key. The OpenAPI probe used a lowercase declaration and confirmed it did not appear in tool inputs (0c126eff, 59681915). Strict OpenSpec validation passed (e72d6729).
- The previous gateway accepted both `X-API-Key` fixtures and failed both `X-Service-Key` cases (844c7a13). The rebuilt path uses the same validated saved header during discovery and dispatch. Public HTTPS custom names end in `-Key` and have a 64-byte limit. Reserved header namespaces and mismatched OpenAPI declarations are rejected. The default local fixture header remains supported (54cc9d9e).
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 16 isolated tests passed with no skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (7e4a4983). Both manual formats exercised discovery before approval, owner-only visibility, individual consent, key rotation, redaction, same-origin dispatch and revocation when a definition changed. All 17 test inputs matched before and after the run.
- All 16 TypeScript UTCP tests passed with `./node_modules/.bin/vitest run --no-cache packages/gateway/src/tools/utcp-bridge.test.ts`. All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs` (18901502).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (e82e67ac). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (6d83d61b). The UTCP bridge remains a partial native review and a pending reference review.
- Checked the inventory with `node packages/gateway-rust/tooling/api-inventory.mjs --check`. Regenerated the matrix with `node packages/gateway-rust/tooling/matrix.mjs` and checked it with `--check` at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next verify an OpenAPI security scheme without an operation header parameter. In TypeScript, omitting that parameter and supplying an empty array share a digest. The explicitly declared header produces a different digest because sanitization leaves an empty required array (31518854).

### Cycle 105 · Restore OpenAPI GETs authenticated by a security scheme

- Verified the saved result from the real TypeScript client. Omitting the operation parameters or supplying an empty list yields the same approved descriptor. An explicitly declared required header produces a different digest because sanitization leaves an empty required array (31518854). The previous Rust binary passed the existing header cases and rejected the approved GET that declared its header only in the security scheme. Strict OpenSpec validation passed before the change (e2ee1d18).
- For the supported public HTTPS GET shape, Rust now accepts an omitted or empty operation parameter list after verifying the saved header against the security scheme and origin. It keeps the TypeScript descriptor distinction between that shape and the explicitly declared required header.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 17 isolated cases passed without skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (fe043be1). The owner restored the approved custom header from the security scheme, invoked the GET with an empty parameter list after key rotation and received a redacted result. Adding an explicit header parameter withdrew approval before dispatch. All 17 inputs matched before and after the run.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs` (75094322). The same TypeScript sources passed the 16 UTCP integration tests in Cycle 104 (18901502). The API inventory check passed (eee21d42).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (91039fc6). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (fc0c5578). The UTCP bridge remains a partial native review and a pending reference review.
- Regenerated with `node packages/gateway-rust/tooling/matrix.mjs` and verified with `--check` at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next verify one query string on an approved vault-backed HTTPS OpenAPI GET. The TypeScript client sent the saved header with and without the argument and withdrew approval when the optional input became required (c1551c98).

### Cycle 106 · Restore a vault-backed OpenAPI GET with one query string

- Verified the real TypeScript client's optional query behavior (c1551c98). Omitted and false required flags share a digest. A supplied value becomes one encoded query pair, and changing the input to required withdraws approval. A second TypeScript probe confirmed that an approved required query uses the saved header (88ec71ef).
- The previous Rust binary returned a discovery error for both vault-backed query variants and passed the earlier header cases. Strict OpenSpec validation passed before the change (f771dec4). The public OpenAPI converter now accepts the same bounded string query schemas with vault authentication. The existing dispatch path encodes the argument, supplies the saved owner's key and checks the reviewed definition before the request.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs` (332f4dc6). Rust formatting, Node syntax and `git diff --check` passed (e9b28343).
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 19 isolated cases passed without skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (29171365). The binary omitted the optional input, encoded one supplied string and refused invalid or undeclared credential inputs without making a request. The owner consent and key rotation checks passed, and changing the query schema withdrew approval before dispatch. All 17 tracked inputs matched before and after the run.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (0a5cd116). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (8314740c). The UTCP bridge remains a partial native review and a pending reference review.
- `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (4e1220cd). Regenerated with `node packages/gateway-rust/tooling/matrix.mjs` and verified with `--check` at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next verify two GETs under one vault-backed OpenAPI approval. The TypeScript client restored both tools and withdrew both before dispatch when a sibling definition changed (88ec71ef).

### Cycle 107 · Restore grouped GETs in a vault-backed OpenAPI manual

- Verified the real TypeScript client's grouped approval (88ec71ef). It restored both GETs, sent the saved header and one encoded required query value for the requested tool, and withdrew both tools when a sibling definition changed.
- The previous Rust binary passed the credential-free group and returned a discovery error for the vault-backed group. Strict OpenSpec validation passed before the change (6e7e305e). The public OpenAPI converter now permits the same bounded group with the reviewed saved header. The existing whole-manual digest, owner visibility and individual consent apply to both tools. Rust formatting, Node syntax and `git diff --check` passed.
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 20 isolated cases passed without skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (dde20f68). The owner restored two GETs under one approval, rotated the key while awaiting consent and dispatched only the approved GET with an encoded query. Changing a sibling withdrew both before dispatch. A malformed sibling withheld the group at startup. All 17 tracked inputs matched before and after the run.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs`, and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (6e48690b).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (bc58f4bf). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (c2a62329). The UTCP bridge remains a partial native review and a pending reference review.
- Regenerated with `node packages/gateway-rust/tooling/matrix.mjs` and verified with `--check` at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next verify two GETs under one vault-backed JSON approval. The real TypeScript client restored both tools, dispatched only the selected GET with the saved header and withdrew both when a sibling changed (67a472fc).

### Cycle 108 · Restore grouped GETs in a vault-backed JSON manual

- Verified the real TypeScript client's grouped approval (67a472fc). It restored both JSON GETs, sent the saved header for the requested tool, redacted the echoed key and withdrew both tools when a sibling definition changed.
- The previous Rust binary passed both OpenAPI group cases and returned a discovery error for the vault-backed JSON group. Strict OpenSpec validation passed before the change (538c2b1a). The Rust converter now checks each GET against the saved public HTTPS origin and retains the header placeholder for every eligible tool. Existing descriptor, input and count checks apply to the whole group.
- Strict OpenSpec validation passed after reconciling the earlier single-tool scenario. Rust formatting, Node syntax and `git diff --check` passed (5bf65bd4).
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 21 isolated cases passed without skips in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` (a04ce609). The owner restored two JSON GETs, rotated the key while awaiting consent and dispatched only the approved GET. A sibling change withdrew both tools before dispatch. An off-origin sibling withheld the group at startup. All 17 tracked inputs matched before and after the run.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs`, and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (564ec8b7).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (1f4b392c). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (f8024046). The UTCP bridge remains a partial native review and a pending reference review.
- Regenerated with `node packages/gateway-rust/tooling/matrix.mjs` and verified with `--check` at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next verify the public startup limits against the saved TypeScript run. The real TypeScript client processed nine approved and nine unapproved manuals in saved order and skipped a disabled row (3194a440). Rust currently reserves eight slots for each public category.

### Cycle 109 · Review more saved public UTCP manuals at startup

- The TypeScript gateway loaded real saved configurations and processed seventeen approved and seventeen unapproved manuals in saved order. It skipped the disabled row and published only the approved tools (07d9cd76). The previous Rust binary stopped after eight per category and never requested either ninth manual (3d76f66c).
- Rust now reserves sixteen public startup outcomes for each category and sends discovery requests one at a time in file order. Explicit local batches still reject a ninth selector. The existing destination, cancellation, owner and approval checks cover every selected row. Rust leaves a seventeenth eligible row in each category disconnected. TypeScript visits both seventeenth rows.
- Strict OpenSpec validation passed before the change (e8b97ec7). `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 22 cases in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` passed without skips (1a16262e). The fixture verified order, one request in flight, no disabled or overflow requests, owner-only approved tools, review-required listings for unapproved rows and unchanged saved data. All 17 tracked inputs matched.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs`, and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (2542c910).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (ca3b6ccf). It still lists both `utcp-server-tools.ts` and `utcp-vault.ts` as missing mappings. The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (a677c806). The UTCP bridge remains a partial native review and a pending reference review.
- `node packages/gateway-rust/tooling/matrix.mjs` and `--check` passed. The live page matched the generated matrix at 753 of 756 mapped interfaces and six of 1,297 green squares (3c13fd05). Both private WebSocket exclusions retain their evidence. Next verify a prefixed vault-backed header over public HTTPS. The TypeScript add and review tools saved the placeholder with its prefix, restored the approved tool and sent the prefixed current key on discovery and dispatch after rotation. The response redacted the echoed key (32a87f2b).

### Cycle 110 · Restore a vault-backed HTTPS API key with a Bearer prefix

- The real TypeScript add and review tools saved the prefixed placeholder and restored it for approved JSON and OpenAPI GETs (32a87f2b, fedf3876). Both used the current vault key after rotation and redacted the echo. OpenAPI also omitted the header from the tool's input schema.
- The previous Rust binary passed the existing HTTPS cases and excluded both prefixed manuals from the owner's listing (d00b98f9). Rust now accepts the literal Bearer prefix for an existing supported header on public HTTPS. The approved descriptor keeps the complete placeholder. The pinned connection receives the composed header as sensitive and the response redactor receives the raw key. Unsupported prefixes, mismatched auth declarations and prefixed local HTTP fail validation.
- Strict OpenSpec validation passed before and after the edit (76901989, 657c9a0d). `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_intake utcp_digest utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed 40 library and three binary tests. All 24 cases in `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` passed without skips (35eb3b8a). The prefixed cases checked owner-only tools, no dispatch after denied consent, key rotation while awaiting consent, redaction of the echoed key, and withdrawal after a definition change. The off-origin cases sent discovery only. All 19 tracked inputs matched.
- All 88 inventory and ledger tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs`, and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (1eb9d524).
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component and reference entries and 53 changed references (0a67634e). The separate `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (00e8642b). The UTCP bridge remains a partial native review and a pending reference review.
- `node packages/gateway-rust/tooling/matrix.mjs` and `--check` passed. The live page matched the generated matrix at 753 of 756 mapped interfaces and six of 1,297 green squares. Both private WebSocket exclusions retain their evidence. Next use the existing Rust boot-test harness to verify the configured UTCP service through the gateway binary. The inventory requires a named Rust integration test for a mapping. The isolated HTTPS suite continues to verify public startup and dispatch.

### Cycle 111 · Verify configured UTCP connections through the Rust binary

- The TypeScript startup fixture verified saved order, skipped disabled manuals, isolated a failed discovery, used the saved owner's vault key and required approval before registration. Its saved output is in `.jait/artifacts/gateway-rust/utcp-configured-startup-reference-Zt0yC3.log`. Strict OpenSpec validation passed (`d1a3bf12`).
- The first warm Rust run stopped at the missing `record_subscription` method (`12f65f0d`). The next run reached an undefined `input` in the local thread path (`9ad2358e`). Removed the two unused usage declarations from that path. The direct chat path passes its provider and model with the usage summary (`42192295`).
- `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --test binary_boot_services --test binary_tool_policy --no-fail-fast -- utcp_configured_connections_restore_reviewed_tools_for_the_saved_owner utcp_intake utcp_audit_redacts tool_discovery_respects_visibility_over_http_and_mcp` passed four binary tests (`d7601328`). The new boot test verified saved discovery order, a disabled manual receiving no request, renewed review after a definition change, owner-only tools and preservation of the saved file. `bash packages/gateway-rust/tooling/verify-utcp-public-https.sh` passed all 24 cases without skips against the warm binary. All 24 tracked inputs matched (`4488ce1d`).
- Added `tests/boot/utcp.rs::utcp_configured_connections_restore_reviewed_tools_for_the_saved_owner` to the service evidence. `node packages/gateway-rust/tooling/api-inventory.mjs --write` retained all 756 interface keys and every other row, including both private WebSocket exclusions (`d4f71af3`). All 88 tests passed with `node --test packages/gateway-rust/tooling/{api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs`, and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (`affc8a12`).
- The original ten open entries now have reviewed outcomes. Nine have passing gateway mappings. The desktop notification has a passing socket exclusion test. The internal shutdown checkpoint was added to the inventory later and also has a passing exclusion test. All 551 HTTP entries and 41 services have mappings. The matrix has 754 of 756 mapped entries and six of 1,297 green squares.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1 with 15 missing component mappings, 15 missing reference entries and 53 changed references (`b8bbb451`). The UTCP server tools and vault source files are among the missing mappings. The separate post-mapping `node tests/contract/run.mjs coverage` audit exited 1 with 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (`e3fdc57f`). The source inventory and declaration parity checks both failed. The saved report is in `.jait/artifacts/gateway-rust/utcp-mapped-contract-coverage-T77Osc.json`.
- `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` passed (`2d95c34c`). The live HTTPS response matched the generated HTML (`7b78613a`). Strict OpenSpec validation passed (`c21d3a09`).
- The loop completion verifier rejected closure at revision 377. Its interface check exited 1 and printed one missing and one untested WebSocket candidate. Both candidates carry passing exclusion evidence. The protected-file check reported changes to 77 existing test or specification files since the goal started, including files outside the gateway work. These changes remain in the shared checkout. The loop is blocked on completion verification.
- Rust reviews up to sixteen approved and sixteen unapproved saved public HTTPS manuals at startup. TypeScript also visits enabled rows past those limits. Next compare the `utcp.add_manual` ownership and consent checks with the TypeScript settings tool. The UTCP server tools and vault component reviews remain open.

### Cycle 112 · Run protected gateway checks in isolated Linux fixtures

- The previous goal compared a shared checkout with its original test snapshot. Its 77 changes include unrelated work. Preserve that paused record. The current diff review covered changed guard-sensitive assertions, terminal approval, inventory and coverage handling, plus a scan for skipped tests and removed Rust test names. It cannot reconstruct every historical change from HEAD.
- The warm runner compiled four binaries but host startup correctly refused a second gateway (dcb2f19c). `bash packages/gateway-rust/tooling/verify-matrix-binaries.sh` built with the same runner and passed all four exact tests in separate offline containers (c194076f). These cover shutdown recovery, desktop sharing, browser approval and revocation, and saved UTCP ownership. No service restart or lock exception.
- `node --test packages/gateway-rust/tooling/{matrix-interfaces,api-inventory,api-inventory-ws,routes-inventory,services-inventory,client-inventory,matrix-map,progress}.test.mjs tests/contract/tooling/source-review.test.mjs` passed 97 with no skips (7ae7b4d0). The additional regression requires both exact private-event tests and native mappings on every other row. Neither exclusion earns broadcast or comparison credit. `node packages/gateway-rust/tooling/api-inventory.mjs --check` and strict OpenSpec validation passed. Regenerate with `node packages/gateway-rust/tooling/matrix.mjs` and verify with `node packages/gateway-rust/tooling/matrix.mjs --check`.
- Last replacement audits remain failed (cycle 111). Native preflight reported 15 missing components, 15 missing references and 53 changed references. Contract coverage reported 29 unmapped files, 145 changed fingerprints and 3,495 pending requirements. Next compare utcp.add_manual ownership and consent, then test a focused improvement. A private-event comparison still needs an independently demonstrated advantage and review before any green credit.

### Cycle 113 · Reject conflicting owner fields before UTCP discovery

- `python3 scripts/artifact-retention.py --run utcp-ownership -- bun packages/gateway-rust/tooling/verify-utcp-ownership.mjs` (2d3d6abe) loaded the last owner from the live TypeScript loader. The add tool defaults to dangerous consent. Five denied calls left storage untouched, covering scheduler, workflow, an MCP client without settings access, a non-owner and another user's manual.
- Before the fix the Rust binary reported an offline manual (67013e97). The shared reader now rejects duplicate decoded keys within each JSON object. `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib -- runtime::utcp::` passed 39 tests. `bash packages/gateway-rust/tooling/verify-matrix-binaries.sh` passed five offline binary tests (d6139b2e). The conflicting file stayed unchanged, the listener saw no connection and the diagnostic omitted both owners. Valid saved tools still loaded for their owner.
- The comparison covers configured startup only. Rust still lacks `utcp.add_manual`. Next verify the authenticated owner and consent path before allowing any write, including a fresh ownership check against stored rows under the write lock. Both private events remain excluded. Cycle 111's failed native preflight and contract coverage still block replacement.
- Cycle 112's `node --test` command passed all 97 tests (4b401125). The first inventory check flagged stale Markdown. After adding the second startup test to that entry, `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (52a7c897). Both `openspec validate reject-ambiguous-utcp-ownership --strict` and `openspec validate track-rust-gateway-progress --strict` passed (0f2837a2).
- `node packages/gateway-rust/tooling/matrix.mjs` and `node packages/gateway-rust/tooling/matrix.mjs --check` passed (11d7aa97). Seven of 1,297 squares are green. All 754 public mappings remain and the two private events stay blue. Of 539 TypeScript files, 316 have verified unchanged entries and 53 credited references need review.

### Cycle 114 · Validate saved UTCP approvals in the owner's manual list

- `python3 scripts/artifact-retention.py --run utcp-management -- bun packages/gateway-rust/tooling/verify-utcp-ownership.mjs` reproduced five denials and the last-owner result (49adda77). `python3 scripts/artifact-retention.py --run utcp-approval -- bun packages/gateway-rust/tooling/verify-utcp-approval.mjs` ran the live TypeScript list and add handlers with a simulated manager and no network (65b558dc). Four malformed nonempty digests appeared approved. When the manager still named the caller but the stored row named another owner, add replaced that row. This direct handler comparison does not exercise the consent prompt.
- TypeScript checks the cached owner before entering its per-path write queue. The queued callback reloads the file but filters the target by ID alone. Rust has no add handler. Keep its settings authority restricted to settings.get and settings.update. A future writer must check the authenticated interactive owner, require consent for the exact change and recheck the unique stored owner under the write lock.
- `bash packages/gateway-rust/tooling/verify-matrix-binaries.sh` reproduced the false approval on the original Rust binary (66b5ee4e). The listing now uses startup's existing digest validator. A saved digest says nothing about whether the current definitions match. Reviewed the exact two source changes against all nine previous startup evidence files (7520b4bb). The bridge remains partial and the server tools lack a native source mapping. Both migration audits from cycle 111 remain open.
- With nightly incremental builds and two build jobs, `node packages/gateway-rust/run.mjs test -p jait-gateway --lib -- runtime::utcp::` passed 39 tests and `bash packages/gateway-rust/tooling/verify-matrix-binaries.sh` passed all six offline binaries (63a2eae3). The new test checked seven saved values, an owner change within the same session and unchanged storage. The existing valid startup and conflicting owner tests passed again. The comparison inputs matched their recorded hashes (6b3c7916).
- The cycle 112 `node --test` suite passed all 97 tests and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (25eba8ee). The new binary is the fourth test for POST /api/tools/execute. An extra HTML check incorrectly expected a blue square. The existing floor-plan comparison still supplies its green credit (929e3c6b). The UTCP result adds no new green square.
- `node packages/gateway-rust/tooling/check-native.mjs --preflight` failed (20a75fc1) with 15 missing mappings, 15 missing reference entries and 53 changed references. Both UTCP server tools and vault remain absent from both inventories. Next test how an owner change during consent affects a proposed write, with no live registration or discovery.
- The separate `node tests/contract/run.mjs coverage` audit exited 1 (c6b1766e). Its report lists 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements. These include 299 pending source reviews. Both migration gates remain blocked.
- `node packages/gateway-rust/tooling/matrix.mjs` and the same command with `--check` passed (2c34feda), as did strict OpenSpec validation for validate-utcp-saved-approval and track-rust-gateway-progress. Seven of 1,297 squares remain green. Both private events remain blue.

### Cycle 115 · Recheck the stored UTCP owner during staged consent

- Strict validation of stage-utcp-owner-consent passed. `python3 scripts/artifact-retention.py --run staged-approval -- bun packages/gateway-rust/tooling/verify-utcp-approval.mjs` and the staged-owner run of `verify-utcp-ownership.mjs` reproduced the stale overwrite and five denials (16f6e38f). TypeScript checks the cached owner and then removes every matching ID from the reloaded file inside the queue (f86538c5). The mock manager performs no discovery.
- Reviewed the test-only module and comparison inputs (be3ff0d8). The proposed plain GET row derives ownership from the supplied caller. A one-time prompt names the session, action and exact row. Staging rereads the scoped file after consent and rejects changed or ambiguous targets. Authentication, expiry, cancellation and serialized commit remain outside this model. The live tool stays disabled. The existing startup comparison covers duplicate fields only. No additional green credit.
- Under umask 0002, the first Rust run correctly rejected the group-writable test fixture before consent (9af7efe2). The fixture now creates its file with mode 0600 on Unix. The tests assert the prompt ran before checking the post-consent rejection, including ownership changes, duplicate targets, deletion, and edits. The existing permission check stays in place. `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs test -p jait-gateway --lib -- runtime::utcp::` passed all 41 tests (8668f3f5).
- `bash packages/gateway-rust/tooling/verify-matrix-binaries.sh` passed all six checks in containers with networking disabled (1daa2ead). The 97 inventory regressions and `node packages/gateway-rust/tooling/api-inventory.mjs --check` passed (38e06b13). The staged consent model only runs in unit tests. Rust still needs authenticated, one-time consent and a serialized commit check before it can expose manual writes. Seven of 1,297 squares remain green.
- Native preflight failed with 15 missing component mappings, 15 missing reference entries and 53 changed references (6fc60104). The separate contract coverage audit failed with 29 unmapped files, 145 changed source fingerprints and 3,495 pending requirements (e8bb3e92). Both gates still block replacement. Next verify one-time consent through the Rust consent manager using the authenticated session and owner.

### Cycle 116 · Bind staged UTCP consent to the authenticated owner

- The offline TypeScript consent executor and manual handler saved after an explicit one-time approval, denied a rejected request, and saved under session-wide approval without opening a fresh prompt (`b6b3492f`). The comparison used disposable storage and a simulated discovery manager. All ten recorded source fingerprints still match.
- Rust stages the exact proposed GET manual in the native consent queue for the authenticated installation owner and active chat. Only an explicit one-time decision by the original owner authorizes that proposal. The staging path rechecks the chat and saved target after consent. Cancellation, visibility after ownership changes and the final stored-owner check under the commit lock still need verification before the public writer can be mounted.
- The 47 focused Rust tests passed (`c6b6d44c`), including rejection of implicit consent, expired requests and owner changes. A broader run passed 108 and failed four persistence tests. All four also failed in the archived baseline (`d4ec8832`). The six offline binary checks passed (`8b147cfa`). All 97 inventory regressions passed, with 754 of 756 interfaces mapped and both private events retained as exclusions (`19e6584b`).
- Separate migration checks still fail. Native preflight reports 15 missing component mappings, 15 missing reference entries and 53 changed references (`8e9578c8`). Contract coverage reports 29 unmapped files, 145 changed source fingerprints, 1,084 verified declarations and 3,495 pending requirements (`098b24db`). The unmounted staging path adds no green credit.
- Prioritize the 36 absent source rows in the next cycles. Review the shared Floorplan and Dependency Review commands as independent components. Keep the platform and test fixture dispositions explicit and require fresh evidence before changing their matrix status.

### Cycle 117 · Verify the native packaging commands

- The Rust build-tools crate already has native commands for Messenger bundling and desktop packaging. Twenty offline Rust tests passed for their plan, exit, runtime-version, dependency and path handling (`374a8cd4`). Eight calls against the live Node reference passed with synthetic project files and a fake Bun subprocess (`80674c14`).
- The two source ledger rows now show partial migration. The gateway build still calls the Node Messenger wrapper. The desktop release still calls Node and its current dependency installer filters optional packages by OS, CPU and libc and selects target-specific node-pty prebuilds. Those behaviors still need native coverage. No new green credit.
- Native preflight still reports 15 missing component mappings, 15 missing reference entries and 53 changed references (`236eb22d`). Both production packaging paths remain in use.

### Cycle 118 · Tokenize script text before hashing Floorplan exports

- Rust now uses its HTML tokenizer to identify script bodies when building a Floorplan export policy. The surrounding export still scrubs the selected data and blocks network connections. Eleven offline reference cases passed for comments, raw text, script attributes, escaping and line normalization (`812b8cfe`). For a quoted greater-than sign, the Node reference hashed part of the attribute, while the isolated Rust export test matched the hash of the script text (`2b9f2a86`, `07042fd3`).
- Six focused Floorplan checks passed. The same offline run also passed the session-root binary comparison and all six inherited binary regressions, including both private event exclusions (`07042fd3`). The earlier Rust lookup credit was refreshed against the current source. The shared page-safety row is partial while local policy, editor links and standalone generation still use JavaScript.
- The strict OpenSpec and 97 inventory checks passed, with 754 of 756 interfaces mapped (`01467897`). A pre-build retry corrected ambiguous tokenizer name comparisons. The isolated suite verified the corrected source.

### Cycle 119 · Preserve the optional thread activity preview flag

- The typed Rust API boundary now preserves omitted, true and explicit false `detailsDeferred` flags, while rejecting null and other field types. A TypeScript typecheck and the in-memory thread preview test passed (`8715489a`, `4c9187e4`). Both narrow Rust regression tests passed in the same offline build as the Floorplan checks (`07042fd3`).
- The API contract row is partial. The production routes keep their current serialization paths. Additional provider and plan fields still need comparison and the focused wire tests add no green credit.
- The four prioritized rows moved from absent to partial. The next Floorplan query cycle can use twelve offline `overview` reference cases that cover ordering, byte formatting, fallback behavior and a UTF-8 byte order mark (`a5533a3f`).
- The regenerated matrix retained all rows, with 32 absent sources, 754 of 756 mapped interfaces and seven of 1,297 green squares (`75352d46`). Final native preflight still failed with 15 missing component mappings, 15 missing reference entries and 53 changed references (`00e3fdeb`). The independent contract coverage audit failed with 29 unmapped files, 145 changed source fingerprints and 3,495 pending requirements (`8d200d98`). Neither audit permits cutover.

### Cycle 120 · Render scoped Floorplan overview requests in Rust

- The gateway now renders plain overview requests directly from the project-scoped graph. Bounded reads, output limits, and the bundled command fallback cover unsupported inputs and other query commands. Twelve offline Node reference cases established the expected formatting and fallback behavior (`a5533a3f`). The graph-query source is partial. The viewer, generated CLI and remaining commands still use the shared JavaScript.
- The warm offline run passed eleven focused checks (`26ddcb9b`). They covered exact overview output, fallback and truncation, project scope, the existing owner-root comparison, and inherited binary safeguards. The refreshed owner-root comparison retains its existing green credit. The new overview path adds no green credit. All 97 inventory checks passed (`6206ea91`), with `chat.shutdown` and `resource.worker-changed` retaining their binary exclusion tests.
- The separate native preflight still reports 15 missing component mappings, 15 missing reference entries and 53 changed references (`5cb40fde`). Contract coverage still reports 29 unmapped gateway files, 145 changed source fingerprints and 3,495 pending requirements (`7489993c`). The gateway replacement gates remain open.
- Four offline Node cases for the recent-work command covered a missing graph, an empty change set, legacy paths in unattended mode, and cached and Git changes (`b94ef78a`). This source still awaits its native port.

### Cycle 121 · Honor documented Floorplan overview options in Rust

- The scoped gateway renders overview requests with documented kind and decimal limit options without starting Node. Nine offline Node cases covered ordinary options, both option orders, ambiguous arguments, and other commands (`72b58ea7`). Rust retains bounded reads, scoped graph lookup, output limits, and the original arguments on fallback. The query CLI source moved to partial. The generated CLI and remaining commands still use Node.
- The warm offline run passed 12 checks, including Node output comparisons, missing and out-of-scope graphs, fallback output limits, both private event exclusions, and inherited consent and ownership checks (`52f6e649`). Reverting unrelated fixture formatting left its inputs intact, and the final isolated owner-root binary test passed (`e755b6c6`). The existing comparative review was refreshed. This cycle adds no green credit.
- All 97 inventory regressions passed (`f30f76d4`), and the final inventory check confirmed 754 of 756 mapped interfaces (`21e26359`). Both private events retain exclusion evidence without broadcast credit.
- Matrix generation initially rejected the ledger’s unreviewed status. Both generated formats now include those 15 sources without awarding green credit. Four focused generator and inventory regressions passed. The checked matrix has 30 absent sources, 7 of 1,297 green squares, all 754 public mappings and both private exclusions (`55f56cf1`).
- Native preflight initially reported missing inventory entries and changed references (`06e75e49`). A fresh run passed for all 539 sources with the updated inventory present (`4a018fd5`). The separate contract inventory audit passed with 1,036 verified declarations (`1c8da837`). Strict contract parity failed with 3,721 pending requirements (`c67299f5`). That gate still blocks gateway replacement.

### Cycle 122 · Serialize authenticated Floorplan flow updates

- The Rust gateway serializes saves and deletes for the same normalized Floorplan project path. It holds the lock through persistence, including when a request disconnects after the write starts. The isolated binary preserved all 16 concurrent saves, including requests using an equivalent path with `..`. It also verified replacement, deletion and rejection of an unauthenticated save. The offline TypeScript route fixture returned success for both writes but lost one saved flow. Six offline Node viewer cases covered the existing behavior (`6072dcbd`, `97b3b562`).
- The bundled viewer source moved to partial. Its standalone server and other viewer routes still need separate review. All nine isolated Rust cases passed. The Floorplan save route earned green credit, and fresh TypeScript references and Rust reruns restored the scoped Floorplan lookup and ambiguous UTCP owner reviews (`00571ea9`, `6a6dc5b0`, `6072dcbd`). Five other historical reviews need fresh comparisons after their Rust inputs changed. The matrix retains all 1,297 squares with three green, 29 absent sources and 15 awaiting review.
- All 98 inventory tests passed. The checked inventory preserves all 754 public mappings and both private exclusions. `chat.shutdown` and `resource.worker-changed` passed their existing offline checks without broadcast credit. The POST flow regression was added to its existing mapping, and four meeting-recording path hints were refreshed (`5d013046`, `6072dcbd`).
- Native preflight passed for 539 sources (`e7aa8ce3`). The separate contract inventory audit passed with 1,035 verified declarations (`28da74d9`). Strict contract parity still fails with 3,727 pending requirements (`38427e5a`). The managed gateway stayed active, and UTCP manual writes remain disabled.

### Cycle 123 · Serialize Floorplan refresh subprocesses

- The Rust gateway now queues scan and build subprocesses by normalized project root inside the shared subprocess initializer. The offline TypeScript fixture reproduced a second scan replacing cache generation one with generation two while a refresh build was active (`ce4b5ae9`). The isolated Rust build kept generation one through completion, then ran the queued scan. A scan on a different project finished while the build was waiting, and an unauthenticated scan was rejected. Standalone refresh orchestration still uses Node. The refresh script source moved from absent to partial.
- All 15 isolated Rust cases passed (`c7c35646`). The new POST refresh test extends its existing mapping. The refresh row earned green credit. Fresh comparisons restored five stale ownership, activity, and paired-node reviews and refreshed both Floorplan reviews from the prior cycle (`68d6e79e`). The matrix retains all 1,297 squares with nine green, 28 untranslated sources and 15 awaiting review.
- All 98 inventory tests passed (`e80513c4`). The inventory retains 754 public mappings and both private exclusions. Both private events passed their isolated checks without broadcast credit. An independent team-message change subsequently edited two unrelated assertions in the thread fixture file.
- Native preflight passed for 539 sources (`696200d0`). The separate contract inventory audit passed with 1,035 verified declarations. Strict contract parity still fails with 3,727 pending requirements (`339b6723`). The managed gateway stayed active, and UTCP manual writes remain disabled.

### Cycle 124 · Report the recorded Floorplan build time

- The authenticated Rust status route now reports the graph's recorded build time after the map HTML is copied. It prefers a legacy top-level string timestamp, then the current nested metadata timestamp, then the HTML modification time. The offline TypeScript gateway used the copy time for a current graph, while the bundled status script reported the recorded time. Eight offline cases covered timestamp precedence, invalid metadata and missing HTML (`7530711f`). The bundled status script source moved from absent to partial.
- All eight isolated Rust cases passed, including both private event exclusions (`3a12f559`). Six Floorplan cases passed again after formatting (`e5b51bef`). The GET status row earned green credit. The final rerun and refreshed references also preserved the authorized project lookup, concurrent flow save and serialized refresh reviews.
- The checked matrix retains all 1,297 squares with ten green, 27 untranslated sources and 15 awaiting review. The inventory retains all 754 public mappings and both private exclusions. The GET status regression extends its existing mapping. The two private events retain exclusion evidence without broadcast credit. The 89 inventory tooling checks and 27 progress and source review checks passed, covering all 98 entry checks (`20ea8777`, `d8fb7b01`).
- Native preflight passed for all 539 sources after regenerating the API inventory (`062f7383`). The separate contract inventory audit and its retry flagged three concurrent TypeScript team-chat changes and reported 3,727 pending parity requirements (`89a3afc7`, `09617a51`). Gateway replacement remains blocked. The managed gateway was active, and UTCP manual writes remained disabled (`21da0bb7`).

### Cycle 125 · Read Floorplan JSON saved with a UTF-8 marker

- The authenticated Rust status route accepts a single leading UTF-8 byte order mark in scoped scan, architecture and graph JSON. It keeps existing status fallbacks for invalid files. In five offline comparisons, the TypeScript gateway lost the marked artifacts while the bundled Node reader accepted one leading marker and rejected repeated markers, a marker after whitespace and malformed JSON (`72cfcf1e`).
- Nine isolated Rust cases passed against the pinned source inputs, including the status regression, six existing Floorplan cases and both private event exclusions (`343da223`). The bundled JSON helper moved from absent to partial. The Floorplan GET status mapping gained the regression, and four existing green reviews were refreshed against the tested files.
- The checked matrix retains all 1,297 squares with ten green, 26 untranslated sources and 15 awaiting review. The inventory retains all 754 public mappings and both private exclusions without broadcast credit. All 130 inventory, review and build tooling checks passed (`b8969a5a`).
- Native preflight passed for all 539 sources after the inventory update (`7aacf492`). The separate contract audit found three stale TypeScript team-chat entries and 3,727 pending parity requirements (`b7773e07`). Gateway replacement remains blocked. The managed gateway was active, and UTCP manual writes remained disabled.

### Cycle 126. Refresh the saved Floorplan blueprint

- Rust refresh now uses the saved blueprint plan and architecture from the authorized project. It validates both before replacing the scan cache and holds the project script lock through the build. Invalid plans leave the existing scan, graph and page intact. The ordinary code scan still uses its existing path.
- Four offline reference cases passed (b5c693ec-0597-41bd-ba26-3ec5305409cb). TypeScript refreshed from real source and cleared the blueprint graph marker. The bundled refresh rebuilt the edited plan, preserved the existing artifacts on invalid input and still accepted the explicit from-code workflow.
- Eleven isolated Rust cases passed against matching input hashes (2ca22bba-6c5d-4ac5-b0bb-21c2c869b08a). They cover edited and invalid plans, the same-project lock, seven existing Floorplan behaviors and both private event exclusions. The plan command moved from absent to partial. Its standalone converter and builder still use the bundled scripts.
- The checked matrix retains 1,297 squares with ten green, 25 untranslated and 15 awaiting review. The inventory retains 754 public mappings and both private exclusions without broadcast credit. All 130 inventory and source tooling regressions passed (f3380ffd-e61b-4933-a7e0-aa8c3490db03).
- Native preflight passed separately after the provider move (c74dfe60-bc6e-4c69-b316-e95d632d2dc2). The separate contract audit remains blocked by three changed TypeScript team-chat entries and 3,727 pending parity requirements (3844ef93-dcf2-4b83-82d7-b9ed210a8290).

### Cycle 127. Reject duplicate Floorplan blueprint file identities

- Rust refresh now rejects two planned file paths that resolve to the same lexical identity. It checks the bundled converter's output before replacing the scan cache. The existing map artifacts survive rejection, and unique files keep their original path spelling.
- The offline bundled Node comparison accepted duplicate identities written with an embedded current-directory segment or repeated separator. The Rust binary rejected both forms and retained the scan, graph and page. The isolated run passed all 12 cases against matching inputs, including both existing private event exclusions (7e7254d6-507b-4ffc-9c9b-094a10de748c).
- The blueprint helper moved from absent to partial. The refresh route gained one binary regression and retained its separate green review for preventing a scan from interrupting the build. The checked matrix contains 1,297 squares with ten green, 24 untranslated and 15 awaiting review. It retains all 754 public mappings and both private exclusions without broadcast credit.
- The 98 inventory and source tooling tests passed (e82c1bf2-4d5a-43c9-8067-b7953e2deab1). The separate contract coverage run still flags three changed team-chat entries and 3,727 pending parity requirements (1dc6d324-78f4-4c86-ba6d-4e2182087581).

### Cycle 128. Honor the Floorplan Claude note opt-out

- The authenticated Rust gateway checks the project’s local note inside the script lock before it enables legacy note edits. A project that opted out keeps its local note and both legacy notes, still gets the map, and sees the existing opt-out report. A local note that cannot be read safely also suppresses the note step.
- The offline bundled Node builder rewrote both legacy notes after reporting that the project opted out. Rust preserved all three notes in both build and source-backed refresh. The fixture also checked opt-in, a linked local note, and the Codex, unattended and blueprint modes. All 14 isolated binary cases passed against verified frozen inputs, including both private event exclusions (db72116f-188c-4cc6-82b4-652f040ba16b). The inputs listed for the reviewed Floorplan comparisons match that snapshot. Unrelated chat and team files changed afterward, so the run does not establish a fresh checkpoint for the full gateway.
- The Claude note helper moved from absent to partial. Build and refresh gained three test mappings in total. The build comparison adds one green square, and four earlier Floorplan comparisons were refreshed against the same tested snapshot and their checked offline references. The earlier thread-stop comparison needs fresh verification because its Rust route changed, so the matrix now displays it without green credit.
- The 108 inventory checks and native preflight passed. The separate strict contract audit still reports three stale team-chat entries and 3,727 pending parity requirements (8f883193-a874-4e11-b178-2b0a03d892f9).

### Cycle 129. Refresh Health dismissals in Floorplan exports

- A shared Floorplan page that includes Health now uses the selected project's current saved dismissals. It recounts issues, omits private reasons, and retains the offline export policy. The read stays within the project and rejects linked files.
- The offline TypeScript export retained the build-time counts of one high, one medium and two low. Rust reported one of each with the current dismissals and one high, one medium and three low after they were cleared. The authenticated regression also checked linked-file handling, omitted Health and unchanged inputs. All 15 offline binary cases passed, including both private event exclusions (01d02949-f105-4f0d-b17c-1a6af38d23c9).
- The bundled Health helper moved from absent to partial. The export route gained the new regression and one green comparison, and five Floorplan comparisons were refreshed against tested inputs. The earlier thread-stop comparison still needs fresh verification.

### Cycle 130. Honor configured Floorplan agent modes

- Rust recognizes padded and mixed-case Claude, Codex and none settings during managed builds and refreshes. Missing and unknown settings retain the existing fallback. The build still respects project note opt-out and protects notes in unattended and blueprint runs.
- The offline bundled builder fell back to Claude and rewrote two legacy notes for each padded Codex and none case. The authenticated Rust regression kept the existing notes and recorded the selected modes. All 16 offline binary cases passed, including both private event exclusions (1f73d626-76de-4e61-ab0d-b63e9ea7c144).
- The bundled agent helper moved from absent to partial. The build and refresh mappings gained the regression, and six existing comparisons were refreshed against tested inputs. Three older comparisons need fresh tests after the shared application code changed. Their original reviews remain in the ledger.

### Cycle 131. Preserve dotted Floorplan file labels

- Managed Linux builds and source-backed refreshes now distinguish filenames such as invoice.create.ts and invoice.cancel.ts. Authored labels, graph identities, ownership, import links and canonical inputs stay intact. The alternate scan is passed privately in memory.
- The bundled TypeScript builder rendered both files as Invoice. The isolated Rust gateway rendered Invoice create and Invoice cancel while keeping Preview invoice. All 19 binary cases passed, including both private event exclusions (3508f0ae-f35c-43b8-8dda-c29d8a2e8b8f).
- The bundled naming helper moved from absent to partial. The build and refresh mappings gained the regression. Fresh offline TypeScript references and the isolated Rust tests restored two Activity reviews and the saved UTCP ownership review. The previous thread-stop review remains in the ledger pending fresh verification.

### Cycle 132. Preserve nested Next Pages screens

- Authenticated managed Linux builds and source-backed refreshes preserve distinct screens when an index directory would collapse their URLs. Existing URL IDs now point to the ordinary pages they represent, and the nested pages receive distinct IDs. The canonical project inputs stay intact. The adjusted hints travel with the private alternate scan.
- The offline bundled scanner and builder merged two page pairs at / and /settings. The isolated Rust gateway kept their ordinary peers and added /index and /index/settings. All 19 offline binary cases passed, including both private event exclusions (b2b358de-3f45-44ac-91f9-ea9e5f7aa58c).
- A standalone Rust decision check also covered separate app ownership, an already claimed URL, and a matching URL in a different app.
- The screen helper moved from absent to partial. The build and refresh mappings gained the regression, six Floorplan reviews were refreshed, and the fresh paired-stop reference and isolated Rust regression restored the Thread stop review. A fresh offline title comparison and the exact Rust title case on the same binary retained the paired title review (180522a5-af67-4c1f-95c8-fce5c1328730). The dotted-label regression passed again.
- The regenerated inventory kept 754 public mappings and both private-event exclusions. The checked matrix has 12 of 1,297 green squares and 19 untranslated source rows (2814c6cc-e95b-4d6b-9cc7-36675ce5c0ac). Native preflight passed (25e5790a-e544-42ad-afcd-e16b60af6a0a). The separate strict contract check found three stale Team Chat inventory entries and 3,727 pending requirements (bf944273-225b-4f0d-905b-4f50ffb2e7d3).

### Cycle 133. Scope confirmed Supabase routes

- Authenticated managed Linux builds and source-backed refreshes keep Supabase routes and inferred calls inside the confirmed mount for the same entry file. Sibling, imported and direct routes stay available, and the canonical scan and authored files remain intact.
- The bundled scanner and builder included two out-of-mount declarations and their inferred calls. The isolated Rust fixture omits those declarations, also checks the segment boundary against an already prefixed sibling URL, and keeps route associations and call-site lines after route indexes shift. All 23 offline cases passed, including both private event exclusions (4005c41d-dcbe-404a-aed1-81e47b8e741e).
- The bundled Supabase source moved from absent to partial. The build and refresh mappings gained the regression, and six existing Floorplan reviews were refreshed with their original comparisons intact.
- The regenerated inventory kept 754 public mappings and both private-event exclusions. The checked matrix has 12 of 1,297 green squares and 18 untranslated source rows (5eb26c52-9a67-4639-b774-3ea1f2ab1882). Native preflight passed (a0d7dffc-314c-4c80-9780-c74c1f9a2654). The separate strict contract check found three stale Team Chat inventory entries and 3,727 pending requirements (a6bc4913-9f5f-4a34-9860-a4f626bd57a6).

### Cycle 134. Cancel staged UTCP manual approval

- The private Rust stage checks cancellation while waiting for the authenticated owner's one-time decision and again before returning the approved proposal. Dropping a pending stage resolves its consent request, rejects a late approval and leaves other requests and stored manuals intact.
- In the offline TypeScript fixture, cancellation during a chat approval left the request open until explicitly rejected. Rust cleared the request while preserving the original manual bytes. All six focused tests passed (c2abc920-20b5-4983-b895-935c17e52a9f).
- All 25 offline binary cases passed, including both private event exclusions and an authenticated check that one-time approval cannot enable the public manual writer (1192bdcf-c09e-474a-8294-523e1c7d3000). The run archived and checked 9,749 frozen inputs (57bc4aef-5219-4a6c-8488-19b5767c83af).
- The tools execute route gained the disabled-write regression. The checked matrix retains 12 of 1,297 green squares, 18 untranslated sources, 754 public mappings and both private-event exclusions (ebb49111-a0fc-4d66-a3aa-18695084d815). Native preflight passed (1d0ec8f7-ae5e-421a-a96c-ab5817fdf81f). The separate strict contract check still reports three stale Team Chat inventory entries and 3,727 pending requirements (26f76ed6-0c84-4a67-84e4-12f1c09136f5).

### Cycle 135. Revalidate staged UTCP ownership under the commit lock

- The private Rust commit candidate carries the one-time decision, exact proposal and prior target. The gateway serializes admission for the scoped document within its process. Under the lock it rechecks the caller, active chat, current directory, stored target and cancellation. The candidate retains the guard, and the public writer and discovery stay disabled for this stage.
- Seven offline TypeScript cases used disposable files and a stub manager. TypeScript saved five proposals despite cancellation or a queued caller or target change. Rust refused those changes and kept the manual bytes and unrelated rows. All eight focused tests passed (d70faabe-3662-4e42-9262-52e6ea15985a).
- All 25 frozen cases passed, including both private event exclusions and the authenticated disabled-write regression (24693fd7-f195-4857-a66f-52fa3e3c4bb0). The run archived and checked 9,764 frozen inputs (73ad6890-69e4-410a-8c61-62937a75c0c0). Fresh TypeScript and Rust results restored the existing saved-owner comparison after the scoped reader changed (0a022d01-fe77-4973-95fd-b7bb899194b3).
- The checked matrix retains 12 of 1,297 green squares, 18 untranslated sources, 754 public mappings and both private event exclusions (55081262-880f-4e3b-8359-e1afe0635927). Native preflight passed (288abe20-3619-47e7-97df-8ec0659f5b4c). The separate strict contract check still reports three stale Team Chat inventory entries and 3,727 pending requirements (5902bbf3-3aae-42f6-b73f-8870ba249f5a).

### Cycle 136. Scope inline Bun route tables

- Managed Linux Floorplan builds and source-backed refreshes omit proven unrelated Bun route rows and their inferred calls. Actual inline, static, explicit and indirect routes remain available. An exact source content match is required, and the canonical scan and authored files remain intact.
- The bundled scanner and builder showed two false routes and their inferred calls. The isolated Rust fixture checks their removal through build and refresh, the original call-site lines, and preservation when source has changed since the scan. All 26 offline cases passed (397ac770-0f53-41b9-a31a-90d8d5f78bf2).
- The bundled route-table helper moved from absent to partial. Build and refresh gained one regression each, and six existing reviews were refreshed with their comparison claims preserved.
- The standalone scanner checks and socket-denied bundled graph comparison passed (966f6092-3036-4733-896f-f22784fe850f, 795abc31-9d49-4d1a-a6ca-82e78b1ea9fe). The archive and closeout verified 9,775 frozen inputs (80f7abba-f548-49d0-92e3-5810d0395fa5).
- The checked matrix has 11 of 1,297 green squares, 17 untranslated sources, 754 public mappings and both private-event exclusions (6a3e86af-8967-4902-a8f4-08b463720b2e). The review gate reports one stale Stop comparison after a concurrent threads route edit.
- Native preflight passed (40df590b-c3de-407c-9158-e98555cdff9d). The separate strict contract audit reports four stale inventory entries, a renamed Session Search metadata case still cited under its old name, and 3,727 pending requirements (177cb70a-ff86-4b12-a361-fb99f75dcb11).

### Cycle 137. Recheck comment-only C# sign-in findings

- Managed Linux Floorplan builds and source-backed refreshes re-evaluate an inline auth finding for a uniquely matched C# method-group declaration when the check appears in a trailing comment. The scoped file must match its scan identity. The builder retains explicit authorization, other auth evidence and the same route identities.
- The bundled scanner treated a comment as an inline check and left the route out of its health findings. The isolated Rust fixture checks reported locations, the explicit guard, the old cache after a same-size source edit and the refreshed scan. All 27 offline cases passed (6fc079e5-12e5-462e-8053-b79b981e6238).
- The C# helper moved from absent to partial. Both build and refresh gained this regression. The six Floorplan comparison claims and the paired Stop claim were refreshed with current binaries.
- The offline bundled graph and projected scan confirmed the change (aeadf4d8-8b93-441f-a14b-212e506f5280, 673926ea-76e2-48b8-a9f5-2cad0230cf03). A separate TypeScript replay confirmed the paired Stop comparison (754c6ae5-ebad-4cf0-b43b-20b5c9103bbb). The archive and closeout checked 9,795 frozen inputs (a60abc94-bf43-49c3-af17-fb494e758702).
- The first matrix check showed 12 of 1,297 green squares, 16 untranslated sources, 754 public mappings and both private-event exclusions. The review gate passed at that checkout (9605443a-ef9d-4022-9d6d-2f24ac601e28). Concurrent edits to the Rust application and threads route subsequently made four reviews stale. The matrix now shows 8 green squares. Both Activity comparisons, paired Stop and configured UTCP connections require a fresh review (8b434c81-9d96-47c4-bb8f-6e64bcb304e0). Native preflight passed separately (521bc8f8-c619-4bc9-bd9a-28e9ca2b0546). The separate strict contract audit reports four stale inventory entries, an outdated Session Search test ID, and 3,727 pending requirements (55ed3e97-b46b-437d-8f76-eaa970d82c3a).

### Cycle 138. Scope HTTP links inferred from a Fetch body

- Managed Linux Floorplan builds and source-backed refreshes omit a link when verified source attributes its path only to a supported literal Fetch body. Genuine requests, ambiguous calls, routes, authored files and the saved scan are preserved.
- The bundled build and refresh both drew false links. The isolated binary checks the corrected graph, later and same-line real calls, a source change after the scan and the refreshed scan. All 28 offline cases passed, including the two private-event exclusions and the disabled UTCP writer (1f0fae92-22fe-4a97-8544-225857613907).
- The bundled extractor moved to partial, and build and refresh each gained the new regression. Current frozen results and pinned references were used to refresh six Floorplan reviews and the four stale Activity, UTCP ownership and paired Stop reviews.
- The archive verified 9,813 frozen inputs. All 50 interface and matrix tooling tests passed (f6fa01d5-2982-4416-904d-2f36d51aae9f). The regenerated matrix shows 12 of 1,297 green squares and 15 untranslated sources. It retains all 754 public mappings and both private-event exclusions.
- Native preflight passed independently (ba6fa2d6-62e0-4e31-84da-b105c5e129bc). Strict contract coverage still blocks migration with four stale inventory entries, an outdated Session Search test reference and 3,727 pending requirements (70cf951c-edac-488d-af45-e88192f05946).

### Cycle 139. Verify direct Serverless handler exports

- Managed Linux Floorplan builds and source-backed refreshes omit a proven private Serverless handler and its inferred links. The proof binds a direct target to the exact scoped config and module. Exported, re-exported, duplicate and competing targets remain visible.
- The offline standalone comparison matches the archived scan and retains the private route. Managed scan evidence only covers unambiguous direct routes. The isolated binary checks build and refresh, old caches, same-size edits, and preservation of authored files. All 30 offline cases passed, including both private-event exclusions and the disabled UTCP writer (c49b4db2-c1d9-40ef-88cc-9242ecb13541).
- The Serverless helper moved to partial, and build and refresh each gained the new regression. Six existing Floorplan reviews were refreshed with matching frozen inputs.
- The archive verified 9,833 frozen inputs. The regenerated matrix has 12 of 1,297 green squares and 14 untranslated sources. It retains all 754 public mappings and both private-event exclusions.
- The frozen runner now supplies the checked, read-only bundled skill at the path used by both fixture lookups and passes the pinned Node path through the cleared gateway environment. The existing viewer asset test and the runner regression passed.
- The offline reference preserved the standalone graph and checked the managed route evidence (928aeb13-8ad8-47a0-a17e-e208ada2fea3). The separate strict contract audit reports six stale source entries, an outdated Session Search test reference and 3,727 pending requirements (dfaa06dd-39cb-4193-ba1b-8d371643c072).

### Cycle 140. Scope Nuxt links to real calls

- Managed Linux Floorplan builds and source-backed refreshes drop a composable link inferred only from quoted text in the exact scanned source. Real calls, explicit and merged imports, and ambiguous syntax retain the bundled links. Canonical scan data and authored files remain intact.
- The pinned offline reference retained the false link and the controls. The isolated binary checked both build and refresh, preserved the stale result after a same-size edit until rescan, and passed all 31 cases including both private-event exclusions and the disabled UTCP writer. The reference ran in Jait terminal execution 5025e9e6-23a0-434e-82f8-0d62e363d977 and the binary batch ran in 5d7f99ec-c9cd-4ed5-9c20-95a407d1e1b2.
- The Nuxt helper moved to partial. Build and refresh each gained the new test, and six existing Floorplan reviews were refreshed using the same claims and passing regressions. The closeout verifies 9,848 frozen inputs.
- The checked matrix has 12 of 1,297 green squares and 13 untranslated sources. It retains all 754 public mappings and both private-event exclusions.

### Cycle 141. Preserve the module kind of typed imports

- Managed Linux Floorplan builds and source-backed refreshes use the exact typed module for a proven .mjs or .cjs sibling import. Existing runtime targets, merged links and missing typed siblings retain their recorded links. Canonical scan data and authored files remain intact.
- The bundled scanner chose the generic .ts sibling where the installed TypeScript resolver chose .mts or .cts. The isolated binary checked both build and refresh, preserved the recorded link after a same-size target edit until rescan, and passed all 32 cases including both private-event exclusions and the disabled UTCP writer. The TypeScript comparison ran in 38d1d3ec-9e38-4d81-9c41-aafe6969aca7, the bundled graph controls ran in 52aeb757-e227-4601-894e-a897c45e6d81, and the isolated binary batch ran in 048713bb-db76-4e97-960e-40341ac863a7.
- The module resolver moved to partial. Build and refresh each gained the new test, and six existing Floorplan reviews were refreshed using the same claims and passing regressions. The closeout verifies 9,858 frozen inputs.
- The first compile stopped at a chat caller still supplying excerpts to the new request source argument. The retry passes the same source bundle already used by the adjacent branch, preserving the checkpoint and excerpt fields.
- The checked matrix has 12 of 1,297 green squares and 12 untranslated sources. It retains all 754 public mappings and both private-event exclusions.

### Cycle 142. Link explicit Fetch methods to Express all-method routes

- Managed Linux Floorplan builds and source-backed refreshes link an explicit Fetch method to a proven exact Express app.all route. Existing matches, competing destinations and stale sources preserve the bundled result.
- The bundled scanner and builder omitted the PUT link on the identical fixture. The isolated gateway recovered that link and retained the default Fetch, wrong-method, competing-route and stale-source controls. Both private events remained excluded, and the UTCP manual write route remained disabled. The bundled comparison ran in 6bcd2c8a-8e5a-47c7-9bbf-61f4b47e150b and the isolated binary batch ran in c9f2414a-5f5c-4ee5-9732-483468905f70.
- The shared Floorplan route matcher moved to partial. Build and refresh each gained the new test, and six existing Floorplan reviews were refreshed using the same passing regressions. The closeout verifies 9,873 frozen inputs.
- The checked matrix has 12 of 1,297 green squares and 11 untranslated sources. It retains all 754 public mappings and both private-event exclusions.

### Cycle 143. Keep the desktop Floorplan cache inside its exact state directory

- Linux desktop Floorplan children use an opened Node cache directory beneath their exact private desktop state path. An operator cache override or the Node-disable setting keeps its existing behavior.
- The bundled bootstrap used a trimmed sibling for two valid directory names. The isolated binary checked default, explicit, disabled and nonprivate cache cases and confirmed that the sibling contains no cache files. The desktop fixture checked the Linux server slot, the separate desktop state lock, and restart and shutdown behavior. Both private events remained excluded, and the UTCP manual write route remained disabled. The bundled comparison ran in 803e207a-dc27-49d9-abb2-2a8d09503b32, the directory probe ran in 613bc92d-d962-44b9-af27-134ff8786439, and the isolated binary batch ran in 5907df00-66ac-4506-94f3-08db65df6757.
- The Node bootstrap source moved to partial. Floorplan scan gained the new desktop test, and nine existing reviews passed their original regressions. The closeout verifies 9,908 frozen inputs.
- The checked matrix has 12 of 1,297 green squares and 10 untranslated sources. It retains all 754 public mappings and both private-event exclusions.
- The isolated orchestration workspace double passed against its offline TypeScript fixture in Jait terminal execution 06880862-56de-4030-abfb-799e95d1ed14. Its ledger entry records the test evidence while keeping its production mapping and matrix credit unchanged.
- Native preflight passed independently with 539 entries matching all three inventories in execution 831a9a85-c185-4fe5-9348-6f3e10945ae8. Strict contract coverage reported one outdated Session Search test ID and 3,728 pending requirements in separate execution 38f3e103-07c2-4ea8-8dae-deac18a45e2a.

### Cycle 144. Scope the managed Floorplan viewer page

- The managed viewer opens its HTML through the directory-anchored file reader. A missing or linked file returns the existing missing-map response. An ordinary built map still receives the viewer shim.
- The offline bundled command reported a missing build and left the unattended fixture untouched. All 36 isolated Rust cases passed, including the scoped viewer request and both private-event exclusions (`.jait/artifacts/gateway-rust/matrix-batch-4_cuxs2k/report.json`). Six existing Floorplan reviews were refreshed.
- The standalone opener moved to partial. The checked matrix retains 12 of 1,297 green squares with nine untranslated sources, all 754 public mappings and both private exclusions.
- Separate native preflight passed. The strict contract audit reports an outdated Session Search test reference and 3,728 pending requirements.

### Cycle 145. Preview Floorplan worksheets without writing project files

- The managed query reports the worksheet groups and counts from the authorized built graph. The preview bounds graph size and output and preserves existing worksheets and descriptions.
- Both offline bundled reports match the tested counts. The standalone command removed an existing worksheet and added description entries (`.jait/artifacts/gateway-rust/cycle-145-describe-reference-9fH0F0/standalone-archived.sha256`). All 36 isolated Rust cases passed (`.jait/artifacts/gateway-rust/matrix-batch-or9nkdwn/report.json`).
- The bundled worksheet generator moved to partial, with eight untranslated sources left. The checked matrix retains 12 of 1,297 green squares, 754 public mappings and both private-event exclusions.
- Native preflight passed independently. The separate strict contract audit reports an outdated Session Search case ID and 3,728 pending requirements.

### Cycle 146. Read Floorplan cached changes from the authorized project

- The managed query reads the scoped built graph and refresh cache. It links exact changed paths to cards and treats omitted change lists as empty. It rejects malformed and linked caches.
- The network-isolated standalone comparison found the exact rename card with a complete cache and reproduced its failure with an older cache. All 36 offline Rust cases passed, including both private-event exclusions and the disabled UTCP manual write regression.
- The binary report and its 9,949 verified input records are retained in `.jait/artifacts/gateway-rust/matrix-batch-mn5420gm`. The frozen source manifest is retained in `.jait/artifacts/gateway-rust/cycle-146-closeout-5BaszN`.
- The bundled recent-work script moved to partial. Six existing Floorplan reviews were refreshed. The checked matrix has seven untranslated sources and 12 of 1,297 green squares, with all 754 public mappings and both private-event exclusions.
- Native preflight passed independently. Strict contract coverage reported the outdated Session Search case ID and 3,728 pending requirements in separate execution 59296eab-b377-40c6-b20b-1bd5d2b6c8e0.

### Cycle 147. Verify interrupted Plan Run recovery

- All three network-isolated TypeScript restart tests and all 20 frozen Rust binary cases passed. The composed Plan Run regression kills the gateway with an active worker, confirms the run is paused after restart, rejects a different signed-in account, and lets the owner retry the interrupted task.
- All 9,949 frozen input checksums matched. The comparison and checksums are recorded in `.jait/artifacts/gateway-rust/cycle-147-plan-restart-reference-NztEyL/reviewed-evidence.sha256`. Tracked executions are d39b1b4f-8cb1-4d1a-8d7a-5bd19bb82bde and e8fee1cb-1103-4a21-9e7f-8a829b1d66a2.
- The crash child remains a test-only source. The checked matrix shows 12 of 1,297 green squares and seven untranslated sources. It retains all 754 public interface mappings and both private-event exclusions.
- Native preflight passed independently in execution 7b38d47a-c7e6-4fb0-a3bd-6d15a462c966. Strict contract coverage reported the outdated Session Search source case and 3,728 pending requirements in separate execution c14c9d85-4b3d-421e-8811-e766b20e1d7f.

### Cycle 148. Reject linked staged update files on Linux

- The staged package inspector opens manifests and runtime entries through a directory-anchored reader. It rejects linked entries and directories at required file paths. The offline bundled JavaScript inspector accepted the ordinary package, a linked dependency manifest, a linked runtime entry and a directory at a required file path. Reference execution b74fcd50-bf53-405a-bfd7-b489d04fedee saved the results in `.jait/artifacts/gateway-rust/cycle-148-update-reference-a3g8C6/reference.log`.
- Both focused Rust unit cases passed. The first binary attempt stopped before package inspection. Mounting the fixed npm and activation stubs read-only kept the private writable fixture mount non-executable. All seven isolated binary cases then passed in execution 70c06bdc-e6a3-4f0f-bf9b-7ae5dcdbd112, including both private-event exclusions. The update route checked authentication, rejection with stage cleanup and no activation handoff, and handoff arguments for an ordinary package.
- All 9,955 frozen input records matched. The report is `.jait/artifacts/gateway-rust/matrix-batch-a0_l6bfo/report.json`. The matrix credits the scoped update apply comparison and retains all 754 mapped public interfaces and both private-event exclusions.
- Native preflight passed independently in execution ec71d3a2-dafa-4683-a4c1-327b9be3bfe5. Strict contract coverage reported the obsolete Session Search case ID and 3,728 pending requirements in separate execution 5f2302f8-6745-414e-9793-9229588ae0d9.

### Cycle 149. Resolve npm shrinkwrap in the offline native inventory

- The Linux gateway binary reads one explicitly selected npm package directory through the scoped file reader. It reports direct dependencies and resolves npm shrinkwrap before an ordinary package lock. Linked, malformed and oversized preferred inputs fail before the command reports results.
- The socket-isolated shared scanner reported version 1.2.3 for the ordinary package lock, no resolution for shrinkwrap alone, and version 1.2.3 when a conflicting shrinkwrap specified 1.4.0. Rust resolved the shrinkwrap-only fixture and reported 1.4.0 for the conflict. The reference reports are in `.jait/artifacts/gateway-rust/cycle-149-dependency-reference-80E0TJ`.
- All seven offline Rust cases and all 9,961 frozen inputs verified in execution 0fccbfe3-4856-4335-b4b4-37a2c2a740e6. The report is `.jait/artifacts/gateway-rust/matrix-batch-asxtesz1/report.json`. Both private-event exclusions and disabled public UTCP manual writes passed.
- The dependency scanner moved from absent to partial for the explicit offline npm command. The checked matrix has six untranslated sources and 13 of 1,297 green squares with all 754 public mappings and both private-event exclusions.
- Separate native preflight passed in execution 18e7cb5b-dace-424e-8e12-c7ae8928c4d8. Strict contract coverage reported the obsolete Session Search case ID and 3,728 pending requirements in separate execution 818cdb27-7e1f-42e1-9187-4e115821c42d.

### Cycle 150. Verify the isolated browser checkout fixture

- The Rust integration fixture serves a synthetic checkout on loopback and exercises it through the composed preview proxy. The owner sees both rewritten redirects and the valid shipping redirect. Anonymous and different signed-in accounts are refused. Missing terms and whitespace-only shipping names return the shipping form. Oversized form bodies are refused.
- The socket-isolated TypeScript fixture preserved both normal redirects, accepted valid shipping and rejected missing terms. It accepted the whitespace-only shipping name. The comparison is saved in terminal execution 36107586-4bc0-4133-a125-cbea6d0da01f.
- The first Rust attempt stopped at closed registration for the second account. The retry used the existing owner invitation flow and passed all seven offline cases. All 9,966 frozen inputs matched in execution 43ccbc04-af61-4b99-b2f6-59c8acff4082. The report and checksums are recorded in `.jait/artifacts/gateway-rust/cycle-150-native-checkout-retry-Ff04CT/reviewed-evidence.sha256`.
- The synthetic storefront source moved to partial for the test-only checkout slice. The checked matrix has five untranslated sources and 13 of 1,297 green squares. It retains all 754 public interface mappings and both private-event exclusions.
- Native preflight passed independently in execution d6181f87-9daa-44d1-ada4-3514b8843113. Strict contract coverage reported the obsolete Session Search case ID and 3,728 pending requirements in separate execution f665e0b0-8066-4aeb-9d91-2acabaefc7d1.

### Cycle 151. Reject incomplete browser benchmark samples

- The test-only Rust comparison validates the full ordered checkout operations before calculating total and per-tool statistics. It matches the TypeScript report for complete samples and rejects omissions, reordering, changed step or tool identities, extra steps and invalid durations.
- The socket-isolated TypeScript reference reported a 12 ms median and one browser click per journey for two complete samples. Mixing a complete and incomplete sample lowered those figures to 2 ms and 0.5 clicks per journey. Reference evidence is saved in terminal execution 618acb18-6b58-4d77-9018-eee10ed6ddb1.
- All nine isolated Rust cases passed and 9,971 frozen input checksums matched in execution d348a784-5790-4445-b1ae-ec093a80dffb. The report and checksums are saved in `.jait/artifacts/gateway-rust/cycle-151-browser-summary-native-p9wEYj/reviewed-evidence.sha256`.
- The browser benchmark flow moved to partial for test-only total and per-tool summaries. The checked matrix has four untranslated sources and 13 of 1,297 green squares with all 754 public mappings and both private-event exclusions.
- Native preflight passed separately in execution 4b8ae987-4d74-44a9-9d98-1eb64a8f4be4. Strict contract coverage reported the obsolete Session Search case ID and 3,728 pending requirements in separate execution 264fab96-a4a4-4486-8a2a-c506001f9324.

### Cycle 152. Verify the bundled Floorplan layout script

- The authenticated native viewer regression checks that both the built page and served page inline the full escaped ELK bundle once. Both pages must authorize the exact inline script by hash and limit connections to their own origin.
- The socket-isolated standalone builder produced the same single inline script and content policy. The report and reference checksums are saved from execution b7102867-c955-49b9-b456-a0949cccb7ad in `.jait/artifacts/gateway-rust/cycle-152-elk-reference-iEcVVB`.
- The first frozen run passed the viewer regression. The inventory scanner then misread a quote in the new assertion and missed a later test. The assertion now uses the equivalent escaped character literal. The fresh batch passed all 13 offline cases and matched 9,975 input checksums. Six existing Floorplan reviews were refreshed using exact reruns and the unmodified reference inputs. The report from execution e91e113f-6c02-47e5-b180-8ff55526508b is recorded in `.jait/artifacts/gateway-rust/cycle-152-floorplan-reviewed-recheck-ihIIRH/reviewed-evidence.sha256`.
- The shared asset moved to partial for verified native build and serving integration. The checked matrix has three untranslated sources and 13 of 1,297 green squares with all 754 public mappings and both private-event exclusions.
- Native preflight passed independently in execution b455e26c-f0ad-4af0-897e-cd87a6ba7097. The corrected inventory passed separately in execution d78e16b8-9203-422b-92bf-74a76f973452. Strict contract coverage reported the obsolete Session Search case ID and 3,728 pending requirements in separate execution 64b0c95d-4694-4e95-9898-1a6f490e3b63.

### Cycle 153. Preserve the interrupted Plan Run attempt across repeated restarts

- The isolated native gateway fixture now checks that a second restart and a resume request without an owner decision preserve the original interrupted attempt and paused run. The existing checks still cover cross-account refusal and the owner's explicit retry.
- All three socket-isolated TypeScript restart tests passed. This reference includes the abrupt crash and explicit owner retry after one restart. The result is recorded in `.jait/artifacts/gateway-rust/cycle-153-plan-restart-reference-host-VPXQxV/reviewed-evidence.sha256` from execution b6b28abd-8056-4677-9f1e-9505c6b6524d.
- The first Rust run confirmed the attempt record and conflict response, but the assertion compared the run update timestamp as well. The retry checks the durable recovery fields. All seven offline Rust cases passed and 9,979 input checksums matched. The report from execution 4d09f7bf-e7d3-41e4-91eb-720bd6ee479e is recorded in `.jait/artifacts/gateway-rust/cycle-153-plan-native-retry-69qjz1/reviewed-evidence.sha256`.
- The Plan Run crash child moved to partial for test-only native coverage. The checked matrix has two untranslated sources and 13 of 1,297 green squares with all 754 public mappings and both private-event exclusions.
- Native preflight and interface inventory passed separately from strict contract coverage. Preflight execution 3bf5d868-e5ba-41b7-b1e4-64768f43191f passed. Strict coverage execution 2eec70e9-f48d-46b8-a1b9-dc4298d1432b reported the obsolete Session Search case ID and 3,728 pending requirements.

### Cycle 154. Verify independent inert workspace fixture results

- The Rust test double now checks that editing one caller's returned location and scope vectors leaves the next caller's results intact. The original fixture contract still passes, including the clean scope and no-merge behavior.
- The socket-isolated TypeScript fixture returned the same inert path and branch, an independent empty scope result, and no integration. The report is saved in `.jait/artifacts/gateway-rust/cycle-154-inert-reference-enO3JE/reviewed-evidence.sha256` from execution 21754eb5-38ef-4d82-b85b-0a725558c417.
- All nine offline Rust cases and 9,983 input checksums passed, including the recent Plan Run crash regression. The evidence from execution 768ba638-a700-41d7-98a1-be3d18e0c039 is recorded in `.jait/artifacts/gateway-rust/cycle-154-inert-native-GOoXeU/reviewed-evidence.sha256`.
- The inert workspace source moved to partial for test-only native coverage. The checked matrix has one untranslated source and 13 of 1,297 green squares with all 754 public mappings and both private-event exclusions.
- Native preflight and interface inventory passed separately in execution f1546925-f329-4e44-9d17-b03e1db7ca8a. Strict coverage execution 597c64b2-1931-49df-aa33-4904b94cd6c4 reports the obsolete Session Search case ID and 3,728 pending requirements.

### Cycle 155. Record native startup readiness for the Node Web Crypto shim

- Both isolated Node reference cases passed. The shim preserved the existing global object by identity and installed Node Web Crypto when the object was absent. Execution 831ea2a5-73db-4ad2-af28-b02eebb4d834 recorded the inputs and results in `.jait/artifacts/gateway-rust/cycle-155-startup-reference-GBmTvE/reviewed-evidence.sha256`.
- The isolated native contract exercised concurrent first use on ordinary OS threads before gateway or Tokio initialization. The existing token operations and key, expiry, and resource checks passed. All 935 native input checksums matched. Execution 527ece8f-c793-45a5-816a-55d0ed6d963d recorded the result in `.jait/artifacts/gateway-rust/cycle-155-startup-native-W3Cugj/reviewed-evidence.sha256`.
- The Node-only shim moved from absent to partial for verified native startup readiness. The tests exercise different runtime mechanisms and the existing comparative credit stays at 13 of 1,297 squares.
- The regenerated matrix and inventory checks passed in execution f50dd28d-0e0c-4214-aff1-c620f9eff065. There are zero untranslated sources, with all 754 public mappings and both private-event exclusions retained. Native preflight passed independently in execution 11a8b797-bb42-42f9-a48c-531017484742. The separate strict contract coverage execution a74c100b-dd7d-4664-9e9e-f585f1db3c62 still reports the obsolete Session Search case ID and 3,728 pending requirements. The managed gateway is active.

### Cycle 156. Verify owner-only question cancellation against TypeScript

- The isolated Question HTTP contract now checks the exact differences for an unowned request and still compares every other response and side effect. TypeScript lists the request and accepts cancellation with a resolution event. Rust excludes it from public listing, returns 409 on cancellation, emits no resolution event, and leaves the request pending. All 12 tests passed in execution 1c010cd2-e767-40a6-903d-1a87e46c5d4d. All 1,993 inputs matched the saved manifest in `.jait/artifacts/gateway-rust/cycle-156-question-http-AA4H9R/`.
- The isolated gateway regression confirmed that requests with absent, empty, or whitespace-only owners cannot be resolved over public HTTP, retain their waiting result, and can still be resolved internally. An authenticated stored owner can cancel their own request. Execution 4f94148f-88f8-43b4-b017-3a31bf5974af passed, with all 934 saved inputs matching. The matrix gives green credit to the cancellation route for the tested unowned-request difference.
- The frozen smoke batch passed all six cases against 9,991 unchanged inputs in execution f93a229c-e158-4535-abbd-1cb30398aa12, including both private-event exclusions. Native preflight and the interface inventory passed separately in execution ffa9e6e2-6bd3-4b22-8cee-3d6883027405. The separate strict coverage audit, execution 558981e1-1a8d-463a-968a-59844bc2192b, reports the obsolete Session Search case ID and 3,728 pending requirements.
- The full offline native-source review passed all 37 suites and 254 registered cases in execution d99bd48c-e1d1-4032-acdb-89a14b6d4fcb. The existing Session Search coverage entry now points to the passing metadata case, which compares the original schema and verifies the two added exact trace selectors. The repair revalidated all 1,098 SHA-256 fingerprints and changed only that case ID and report reference. Separate native preflight passed again in execution ddac0532-840e-477d-8726-90d0bb4cda8b. Strict contract coverage execution 34948fa7-6b53-4f95-a387-342915fe9ac9 found no invalid claims and still blocks migration on 3,728 pending requirements.

### Cycle 157. Map composed gateway evidence for question list ownership

- The isolated differential fixture showed that TypeScript includes the unowned question in the unfiltered and repeated-session-filter lists. Rust omits it and preserves the owned responses. The isolated composed gateway test showed that authenticated lists exclude requests with absent, empty, and whitespace-only owners and do not disclose the first caller's request to the second caller. Both exact tests passed in execution 660871ac-03be-420d-a249-55a8641aeb67, with all 1,995 inputs bound in `.jait/artifacts/gateway-rust/cycle-157-question-list-On92f0/reviewed-evidence.sha256`.
- The public GET route now maps the composed owner test alongside the existing empty-list and authentication checks. Reviewed evidence earns green credit for the public list filter. The cancellation comparison and the two private-event exclusions retain their existing evidence.
- Native preflight passed independently in execution 2fdde1b3-8ce1-4c0e-9e74-9f667d9c4f33, and the managed gateway is active. The separate strict contract coverage audit in execution e639582f-9628-451c-b4c3-a1acab5ba72a found no invalid claims and reports 3,411 pending test declarations and 317 pending source reviews.

### Cycle 158. Verify owner-only submission for pending questions

- The isolated Question HTTP fixture submitted a valid answer to an unowned pending request. TypeScript returned 200, delivered the normalized answer, emitted a resolution event and removed the request from pending. Rust returned 409, delivered no answer, emitted no resolution event and kept the request pending.
- All 13 Question HTTP tests and the composed gateway ownership regression passed offline in execution 1531976c-4481-4973-b09d-5b26987efeb9. All 1,995 inputs matched the saved manifest in `.jait/artifacts/gateway-rust/cycle-158-question-submit-dZaEcJ/`. The submit route earns green credit for the verified difference.
- Native preflight and the public inventory and private exclusion test passed in execution fa97690b-19dc-45cd-a7cb-72a43114a063. The managed gateway is active. The separate strict contract coverage audit in execution e1c0b28f-6e9a-43aa-a756-9dfe5305a3d9 found no invalid claims and still reports 3,728 pending requirements.

### Cycle 159. Verify archived membership on the public project list

- The isolated TypeScript HTTP fixture confirmed that an archived project is listed for its owner and existing member, and hidden from a separate account. An unauthenticated request received 401. The first fixture lacked the session service needed to mount the route. The corrected fixture used the pinned Bun runtime and passed in execution 6cb52ab3-bba8-4e24-a967-a15c44e602b2 with 1,059 matching inputs.
- The frozen Rust gateway returned successful archived lists for the owner and member. The owner saw the project and the member did not. The seven-case offline batch passed in execution f9241771-bc7e-48e6-ac38-217b254bdafa, including both private-event exclusions. The report and input manifest are in `.jait/artifacts/gateway-rust/matrix-batch-205f7lct/`. The public list now maps this regression alongside its existing tests. The route gains green credit and the existing archived project comparison was refreshed.
- Native preflight, the public interface inventory regression and the managed gateway check passed in execution 1e61776e-98e3-4ff4-8639-f009f0e9afb8. The separate strict contract coverage audit in execution e5bf5b85-3782-49d1-803d-b523766892d0 found no invalid claims and remains blocked on 3,728 requirements.

### Cycle 160. Verify the Project Service activity audience

- All 14 Project Service contract tests passed in network isolation in execution c38ab8d8-3a56-4357-af53-4d4fd90bd91a, with 2,682 matching inputs. The pinned Bun reference sent two activity notices to an owner whose membership was also stored, one to a member, and none to an outsider or a revoked member. Execution 8a3b7d11-76fc-4d32-aca1-7760f54f4c6e passed with 1,059 matching inputs.
- The previous freeze predated the latest matrix review. The refreshed frozen run passed all seven offline binary cases in execution 11b2c5bb-efab-4ea1-8a33-4f076aec495f, including both private-event exclusions. Rust delivered one event to each authorized client and stopped delivery to the revoked member. The Project Service source row earns green credit for this bounded difference. The report and inputs are in `.jait/artifacts/gateway-rust/matrix-batch-8uhxyhe8/`.
- Separate native preflight and the public inventory and private exclusion test passed in execution be464783-12fb-4d4a-8c8d-5bb58f8c873e. Strict contract coverage execution c80ebd1b-fb14-482e-b61a-f5191fa98700 found no invalid claims and remains blocked on 3,728 requirements. The managed gateway is active.

### Cycle 161. Verify that private shutdown checkpoints match the interrupted turn

- The isolated TypeScript startup selector admitted turns with matching and stale shutdown checkpoints in execution 64a1d720-bba5-4e86-9558-872d45997e00. All 1,059 inputs matched the saved manifest in `.jait/artifacts/gateway-rust/cycle-161-shutdown-reference-qlhIGX/`.
- In two passes through the Rust offline import command, only the matching turn entered recovery. Its attempt count stayed at one, and the stale turn's marker stayed in the database. All seven frozen binary regressions passed in execution 2ef64615-6ace-4bd4-86ed-970f8e76a694, including the existing replay and socket exclusion tests for both private events. The 10,012-input manifest and results are in `.jait/artifacts/gateway-rust/matrix-batch-393p_n0g/`.
- The shutdown checkpoint square earns comparative credit for turn matching. The matrix requires a current, independently listed exclusion test for private comparisons. The public interface count stays at 754 mapped of 756 listed. Native preflight, the inventory regression, and the managed gateway check passed in execution 48be4ced-28b3-4921-822e-78881f1ccb70.
- The separate strict contract coverage audit found no invalid claims and remains blocked on 3,728 requirements in execution 75ff45d2-f5c7-4243-ae20-048e95cd8b89. The regenerated matrix, inventory and fingerprint checks passed at 19 of 1,297 green in execution 6b8ddc46-2122-4053-b5bf-fe492ef2d460.

### Cycle 162. Verify ownership on the Question HTTP source row

- The isolated TypeScript comparison listed the unowned request and accepted its resolution. The Rust HTTP handlers hid it from lists, refused submission and cancellation, and preserved the pending request. All 13 Question HTTP contracts, 20 resume contracts, and the composed gateway ownership regression passed offline in execution bc53a324-1a43-40ef-8c46-0dd67a84badc. The 2,684 checksums and test reports are in `.jait/artifacts/gateway-rust/cycle-162-question-source-RtC1Nr/`. The source row earns green credit for this ownership behavior.
- All seven frozen binary cases passed in execution 10ec41be-6ae4-4a56-9670-8978253a7f60. Both private events retain their exclusion tests. The desktop notification still has no verified comparative advantage. The frozen report is in `.jait/artifacts/gateway-rust/matrix-batch-4hng3q7g/`.
- Native preflight, the inventory regression, and the managed gateway check passed in execution 7141cf42-e653-43e4-8613-f7ac01c1e476. The separate strict contract coverage audit found no invalid claims and remains blocked on 3,728 requirements in execution bdd8d42f-ac7b-4478-b9b5-5af74e78ccc5.

### Cycle 163. Verify Question Service ownership in reconnect snapshots

- The isolated TypeScript control plane included the owned question and the internal question in the same accessible session. Rust emitted only the owned identity and let the service cancel the internal request. The reference fixture passed in execution 130cce51-1e05-40e6-b943-90b8f169500e with 1,059 matching inputs. The composed Rust comparison and all 34 input and resume contract tests passed in execution bac989ac-ad2f-4921-a9ab-a8981a407ec4 with 2,685 matching inputs.
- All eight frozen binary cases passed in execution 0d94c490-071c-4778-bbc3-7f424a6ed73b, including question owner scoping and both private-event exclusions. The report and 10,021-input manifest are in `.jait/artifacts/gateway-rust/matrix-batch-0apsu2jf/`. The comparison files matched the frozen manifest. The Question Service source square earns green credit. The regenerated matrix and review checks passed at 21 of 1,297 green in execution 21b9469a-ca95-4924-935c-82d16b0049b6.
- Native preflight and interface inventory passed in execution 6ab3c082-b30f-4724-a1ca-4ae247693501. The managed gateway was active. The separate strict contract coverage audit in execution d8770b27-f645-446e-8c98-b309617727a8 found no invalid claims and remains blocked on 3,728 requirements.

### Cycle 164. Bound the desktop smoke shutdown fallback

- Rust's desktop smoke helper now applies the existing ten-second termination timeout after the thirty-second graceful stop deadline. If the child ignores SIGTERM, the helper returns a timeout and leaves the child available for caller cleanup. The isolated Node reference waited after an identical child ignored the signal. The reference comparison and all four existing Node cleanup tests passed in execution 5c0cf8e5-d19e-4e03-abdc-4b3ee89297af. Ten native helper tests and four related Rust contract tests passed in execution 65f91443-d7d7-47e1-ad1a-b1be1cf840a3.
- All seven frozen binary cases passed in execution a545f2e4-b294-47c8-9251-1ee346739ee9, including desktop host shutdown and both private-event exclusions. The report and 10,025-input manifest are in `.jait/artifacts/gateway-rust/matrix-batch-a537goni/`. The comparison source files matched the frozen manifest. The desktop smoke source remains partial because the packaged smoke orchestration has no native counterpart. The regenerated matrix has 21 of 1,297 green squares.
- Native preflight, the interface inventory, and the managed gateway check passed in execution 2d29f26d-150f-4be7-aef3-e5b2f7edddac. The separate strict contract coverage audit in execution 132771e7-a03d-4090-9ecb-49d4747c5d37 found no invalid claims and remains blocked on 3,728 requirements.

### Cycle 165. Stabilize tied Session Search candidates before limiting results

- The isolated TypeScript service picked the first inserted record in both indexes when relevance and timestamps tied. Rust orders by record ID before limiting each index. With either insertion order, the targeted Rust regression returned the same record and excluded another owner's newer record. The TypeScript fixture and input manifest are in `.jait/artifacts/gateway-rust/cycle-165-search-reference-JfTGzB/`. The Rust regression and all 15 history contracts passed in execution dcf1fc7d-eb31-4376-972b-6948097427ef, with 2,684 matching inputs saved in `.jait/artifacts/gateway-rust/cycle-165-search-native-kl6JRS/`.
- All six frozen smoke cases passed in execution 644f5b4b-e4de-4c80-98a5-8a0e982867d9. The report in `.jait/artifacts/gateway-rust/matrix-batch-0z7r5dv4/` verifies both private-event exclusions, and its frozen comparison inputs match the reviewed files. The Session Search source review earns one green square.
- Native preflight, interface inventory and the managed gateway check passed in execution d57fb906-e3ae-47f0-898b-9605c983f8b6. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 5ea984b2-71b9-443f-ac50-02d0c027b6c3.
- Matrix generation, inventory, and review checks passed in execution 5328a33f-6b12-4969-9526-3b609a06b43d with 22 of 1,297 green and all 754 public mappings. Strict OpenSpec validation passed.

### Cycle 166. Redact compact proxy authorization names in UTCP audit copies

- The isolated TypeScript audit helper left compact proxy authorization keys visible and passed 23 compatibility assertions. The Rust audit regression redacts those fields and passes the original input to execution. The scoped rule lives in the audit copy so the classifier used by stored credentials and OpenAPI keeps its prior behavior. The exact audit test and 47 UTCP tests passed in execution 226bc2db-ca33-41a0-a4a2-de3d8509f926 before an invalid trailing runner subcommand. The corrected registry execution 62b20dd6-c91f-4d5a-aad5-c100b8cdc437 passed all 13 tests. The saved input hashes match the current files.
- All 20 offline frozen binary cases passed in execution d81d42b6-78a7-4283-b73a-ce91bc5b375b with unchanged inputs. The report in `.jait/artifacts/gateway-rust/matrix-batch-sg6amfik/` covers both private WebSocket exclusions. The source ledger marks the helper partial pending a full classifier and caller review. The matrix retains 22 of 1,297 green squares.
- Native preflight, inventory and the managed gateway check passed in execution dcbf603c-37cd-4e50-ad3a-2a19aa6254fd. Strict OpenSpec validation passed in execution c634f294-5246-4242-afcf-118c3b65133d. Separate strict contract coverage remains blocked on 3,728 requirements in execution 83bc36e8-4199-4d99-b35b-d7f7aaf4d000.

### Cycle 167. Read bounded Vibe root-journal usage for saved Linux accounts

- Rust uses new, complete records from the default root journal as a fallback and preserves usage reported by ACP. The matched TypeScript fixture counted a multiply linked file and replayed an old record after rename. The five Rust checks passed in execution a03dc04f-dbef-4c0f-b7d4-11eb1fbbb3b6, the matched TypeScript comparison passed in 0da94bc8-6124-49b6-8f53-bc6c4b50a03b, and six TypeScript journal tests passed in 73683a15-d51f-4084-a46d-a33d57497bf5. The source remains partial because custom journal locations and child sessions lack verified coverage.
- The frozen run passed seven of eight cases, including both private-event exclusions and saved ACP account selection, in execution 843d744e-59d1-4985-9961-29e8d0342cfe. The Codex reset-credit case returned HTTP 502. Its fixture writes an executable into disposable storage, and the same isolated image refused direct execution from the noexec mount in execution 33accf0f-0adb-48cc-bdb8-2c9599e29f65. The case requires an executable fixture compatible with the offline policy.
- Both affected reader comparisons passed fresh frozen binary checks with unchanged inputs in execution c55c693f-3c7f-4d97-b6ca-ca0122ac6fe5. The report is in `.jait/artifacts/gateway-rust/matrix-batch-bs8h7e19/`. The TypeScript Floorplan and update references passed in c482d86a-24a8-4eb3-8b9b-c9633fc1b36d and 7622f150-29a1-4ca5-bea2-58382d4841a9. The two existing review fingerprints now match the shared reader.
- Native preflight, inventory and the managed gateway check passed in execution a4cf46cc-4ec2-44c9-9bc0-a206bea0df97. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution f49dd687-3154-4bad-9c58-57d1c436eeec.

### Cycle 168. Check UTCP responses after vault redaction

- Rust's saved public HTTPS tool handler now checks string values again after vault redaction and withholds the response if a credential still matches. The isolated TypeScript reference retained a match after replacement in execution 6ebee303-0b96-4556-b1bb-6d93dd6df512. Both focused Rust tests passed in execution ff81d209-786e-451f-abdf-d1d9ee674243. The reviewed source files matched the frozen inputs. The vault source remains partial because these checks cover saved vault discovery and response redaction.
- All six offline binary cases passed in execution 2229bf13-8a71-4c77-bcf7-e05534cee3a8, including owner-scoped saved discovery and both private-event exclusions. The report is in `.jait/artifacts/gateway-rust/matrix-batch-yib2f46l/`.
- Strict OpenSpec validation and formatting passed. Native preflight, inventory and the managed gateway check passed in execution 337b550b-bdea-4876-8c95-36d4057fe219. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution edb77e6c-5f95-4521-8e9a-e38cf390ece3.


### Cycle 169. Verify authenticated listing of duplicate UTCP manual IDs

- The Rust binary confirmed that neither authenticated owner sees a duplicate saved ID in either order. Each owner sees their own unique manual and listing preserves the saved bytes. The isolated TypeScript reference listed the duplicate for whichever owner appeared last in execution 0c2839b0-4c8f-474c-8f71-4ac30911e02b. The source review is partial because the comparison covers one listing behavior.
- The initial frozen run stopped at the second account’s registration in execution 07c7c8c8-0b27-4f55-8793-c1db54ff01ac. Using the first account’s authenticated invitation fixed the fixture. The corrected frozen run passed all six cases in execution 99e1866d-d7db-49ca-8592-4293c96c1306, with matching source fingerprints. The report is in `.jait/artifacts/gateway-rust/matrix-batch-s7b9yka8/`.
- Native preflight and inventory passed in execution 39f4762a-1d07-431f-967c-dc3dd3dfe0d6. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 9adde44d-d69b-469b-af1d-3030bc3241e5. Manual writes remain disabled.
- Matrix generation, inventory, review fingerprints and all four matrix policy tests passed in execution 8cf3a33c-ce4f-4a11-a0f8-9ddb12084bfb. The checked matrix has 22 of 1,297 green squares, retains all 754 public mappings and both private-event exclusions, and awards no new credit for the partial listing review. Native preflight passed again in execution 3ce0258b-b17c-462f-9b89-1d2bc6bf6c02.

### Cycle 170. Verify duplicate UTCP ownership under the commit lock

- The staged Rust add rejects the pending proposal if a second owner's row for the same manual ID appears while it waits for the configuration lock. The regression checks both row orders and verifies that the saved file remains byte-for-byte identical. The focused run also passed cancellation during the wait and after lock admission in execution 912f4983-f799-4c16-b7c3-68c84c775bed.
- The isolated TypeScript handler replaced both synthetic target rows in either order with discovery stubbed, in execution d0afcb9c. The reference fixture, Rust and TypeScript input hashes, and logs are in `.jait/artifacts/gateway-rust/cycle-170-utcp-lock-65fFfN/`. All seven frozen Rust binary cases passed on matching inputs in execution 5773fd24-981f-4c95-82b4-29350bd1df9f, including the disabled write path after one-time owner consent and both private-event exclusions. This staged comparison earns no new green credit.
- Native preflight and all four matrix policy tests passed in execution 13af4328-bfeb-4582-ae08-1b9223cf7289. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution e58b4041-c315-4cce-afd8-3690f86ffed7.

### Cycle 171. Discard filtered native meeting completions

- Rust sends an incomplete-response error when the provider marks a question or summary as filtered. A filtered summary leaves no saved note and can be retried. The focused case passed in execution 2f410015-3b2d-4dfe-91a0-9e5e96c19358. All eight frozen cases passed with unchanged inputs in execution 3605585d-f212-471a-88bb-48b3ca41bfce, including both meeting fixtures and both private-event exclusions.
- The mocked TypeScript provider returned filtered text for questions and summaries. The authenticated question route also returned the filtered text with HTTP 200 in execution 39ab804a-7a58-4833-a84c-cbd45a579a7a. The matched Rust binary returned HTTP 502 and accepted an answer without a finish reason. The fixtures, manifests and logs are in `.jait/artifacts/gateway-rust/cycle-171-meeting-qoxu9x/`. The question endpoint earns one reviewed green square. The provider source remains partial.
- The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 3f1374af-9411-4a7c-84aa-57fa21763d6d.
- Matrix regeneration and its freshness check passed at 23 of 1,297 green in execution c8c873cd-d374-47a3-8979-cefbc1570db7. Strict OpenSpec, inventory, all four matrix policy tests, and review fingerprint checks passed in execution de92f0bc-6eca-45df-8b49-5cd2efcf917d. Native preflight passed separately with 539 entries and zero issues in execution f36a22db-25b2-441a-a106-5947719a0f6d.

### Cycle 172. Prevent caching of authenticated subscription body errors

- Rust sends the existing `Cache-Control: no-store` policy when the authenticated subscription route rejects malformed or oversized bodies. Both return the existing HTTP 400 response and leave the subscription list empty. The isolated TypeScript route returned 400 and 413 without the header and left the list empty in execution 74d4c50c. A successful GET sent the header on both gateways.
- All eight frozen Rust binary cases passed in execution f16a14f1-ce28-46ca-965d-6a262a42477e. They cover the subscription route, responsibility webhook and private runner, and both private-event exclusions. The current source hashes match the frozen binary and TypeScript reference inputs in `.jait/artifacts/gateway-rust/cycle-172-subscriptions-SlA3xA/`. The POST endpoint earns one reviewed green square. The TypeScript route source remains partial.
- Native preflight, inventory, and the managed gateway check passed in execution 2e56dad4-a4ca-4bf8-be3c-66c55fde9fa4. Separate strict contract coverage remains blocked on 3,728 requirements in execution 782bb0e3-1a8c-4484-89af-4924ed8f9090. UTCP manual writes remain disabled.
- Matrix regeneration and the freshness check passed at 24 of 1,297 green in execution 7f5f0693-4ac5-427a-a4bb-bc67e2684ca0. Inventory and review fingerprints passed in 3de55f67-7ee9-45d8-9c26-7402ad9282b6, all four matrix policy tests passed in de5d782d-3e5d-413e-bdd3-d3bfe1aa5289, and native preflight passed again in 1a095cda-c116-41a1-bd0b-e2e5864861db.

### Cycle 173. Reject conflicting calendar responsibility snapshots

- Rust rejects a calendar snapshot when two eligible copies of one event ID have different projections. The focused regression checks both input orders, preservation of the saved cursor and event count, and acceptance of identical copies. The isolated TypeScript reference scheduled different deadlines for opposite orders in execution 62034cd4-3acc-4021-8e31-7e3fdedcf142.
- All three focused Rust tests and eight frozen binary cases passed in execution 5337367e-6faf-41f4-ad6c-8d9a31ab2bd0, including the existing responsibility and private-event exclusion cases. The source and fixture fingerprints match the manifest in `.jait/artifacts/gateway-rust/cycle-173-calendar-F6H6mL/`. The source review is partial. The calendar regression is a focused library test and earns no new green square.
- Native preflight, inventory, matrix policy and the managed gateway check passed in execution dc92d248-cf0b-48e2-bf00-99306e5002cd. Separate strict contract coverage remains blocked on 3,728 requirements in execution ecff9654-2573-4cce-b2da-25e91ca54ab8. UTCP manual writes remain disabled.

### Cycle 174. Reject conflicting inbox responsibility snapshots

- Rust rejects an inbox snapshot when copies of one eligible message ID provide different evidence. The focused regression checks both orders, preservation of the saved cursor and event count, and recovery with identical copies. The isolated TypeScript reference selected different evidence for the two orders in execution f82eaf2f-9b48-41e4-967d-96bc41e9e769.
- Four focused Rust tests and eight frozen binary cases passed in execution 30df4a82-662d-4d4c-99ad-634ab3895822, including both private-event exclusions. The Rust and TypeScript fingerprints match the manifests in `.jait/artifacts/gateway-rust/cycle-174-email-hpEYAr/`. The agent-sources review remains partial, and its inbox-specific regression runs at the library level.
- Native preflight, inventory and matrix policy passed in execution 6068065f-caa0-4cf1-bc24-3bf8412ed6c1. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 8ec14562-1666-469d-89ec-8f40e05d87a7. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 175. Recheck profile pause before saving an agent source refresh

- Rust rechecks for an active registration with an unpaused profile inside the write transaction. The focused regression verifies that a pending successful fetch and a pending failed fetch leave the saved cursor and event count unchanged while the only profile is paused, and that a valid refresh persists after resume. The offline TypeScript fixture advanced the cursor and emitted an event after the pause in execution 619890e8.
- Five focused tests and eight frozen binary cases passed in execution 651d10fb-519f-4abf-a0e3-ca19396cf828, including both private-event exclusions. The Rust and TypeScript fingerprints match the manifests in `.jait/artifacts/gateway-rust/cycle-175-pause-c81jxY/`. The agent-sources review remains partial. The pause-specific regression runs at the library level and earns no new green credit.
- Native preflight, inventory and matrix policy passed in execution 81af71a9-483b-4ec2-b61a-e9c0534c728e. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution f0c108f9-2777-4733-915c-95b88742aaa7. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 176. Discard incomplete private agent completions

- Rust rejects private Chat Completions replies marked filtered or token-limited before returning their text, including replies with valid result JSON. The offline TypeScript runner returned filtered JSON and rejected token-limited replies in execution 47875a0b. Both accepted an ordinary stop and an omitted finish reason.
- Three focused Rust tests and eight frozen binary cases passed in execution cee33f17-8e70-4cfc-8905-5d5f61b176d6, including both private-event exclusions. The Rust and TypeScript fingerprints match the manifests in `.jait/artifacts/gateway-rust/cycle-176-completion-FmEkoJ/`. The agent-runner review is partial. The finish-reason regression runs at the library level and earns no new green square.
- Native preflight, inventory and matrix policy passed in execution b6db5139-b3dd-4213-9d2d-22efc84a6ea1. Separate strict contract coverage remains blocked on 3,728 requirements in execution 1757e33f-d17a-4b4a-9b83-378a1d686ead. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 177. Preserve private agent checkpoints on provider refusal

- Rust rejects explicit Chat Completions refusals before the private responsibility runner saves reply content. The offline TypeScript runner replaced both the result and checkpoint in execution 2d19af32-9978-4544-b634-5a3126ae48e0. Separate reply-shape fixtures cover null, empty and omitted refusals.
- Eight frozen binary cases passed in execution 39e64fae-af65-4a84-bbf9-ab96de238dc3. The private runner regression kept the previous result, checkpoint and revision and scheduled a retry. The run covered both private-event exclusions. The test-only mock correction removed a spurious inventory route. Review verification compared the production code and binary fixture to the frozen inputs.
- The responsibility runner service earns one reviewed green square. The same binary run and the repeated TypeScript comparison in 0f790923 refresh the existing subscription cache-header square. The TypeScript runner source review stays partial. All four matrix policy tests and the fingerprint check passed in execution 157a8954-be63-4831-a496-3300ec5c1a84. Strict OpenSpec validation passed offline in execution 8c35ab3f-6ee4-4e21-9e3c-c64e0f5f4f8f.
- All 13 focused Rust regressions passed before the test-only correction. The corrected refusal and reply-shape test passed in execution c73c067b-f8fa-4899-98e4-88a75aae0b00. The matrix regenerated and passed its freshness check at 25 of 1,297 green in execution 34576622-7fd8-4490-a9b6-7ee983d303d0.
- Native preflight and inventory passed in execution 1453b0cf-ecea-4176-8da7-96b7b426e0bc. Separate strict contract coverage remains blocked on 3,728 requirements in execution 3d8bdf04-8031-444c-95ac-6fae2ea85a0b. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 178. Reject embedded NUL in private agent checkpoints

- Rust rejects a result or checkpoint containing an embedded NUL before saving either field. The binary regression verifies that both rejection paths preserve the previous result, checkpoint and revision and schedule a retry. The runner then saves a valid reply with Unicode and a newline. The offline TypeScript fixture saved both NUL-containing values and SQLite text projection omitted the suffix in execution fb4c7851-4b9b-4b3a-9278-5c16e1c89550.
- The focused frozen runner and subscription cases passed in execution dee730b7-3f91-499b-ab57-0dc45e57764a. The TypeScript refusal and subscription comparisons also reproduced in execution ba6e1908. The review fingerprints match the frozen sources. The existing runner service square covers both refusal and embedded NUL, and the subscription header review remains current.
- All six protected frozen cases passed in execution 9d18b02e-b787-4472-9da1-7cf9b92bca44, including both private-event exclusions. Strict OpenSpec validation, native preflight, inventory and matrix policy passed in execution 384d7d1b-317d-4b36-a08e-3c2a2043025a. The separate strict contract coverage gate remains blocked on 3,728 requirements in execution c1c825fc-eb5f-4228-93d2-0fdf400d726f. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 179. Reject embedded NUL in responsibility webhook identifiers

- Rust rejects an embedded NUL in either webhook identifier with HTTP 400 before storing an event. The offline TypeScript route stored both events, and SQLite length omitted both suffixes in execution e43afc51-708e-43f4-b4a8-7db1f3e822b9. The Rust binary test uses a valid token, verifies that both rejected requests leave the work list empty, and verifies that two valid deliveries with a Unicode revision produce one work item.
- All eight frozen binary cases passed in execution 55dcd7f2-42b3-45de-9615-9a4719ee05f9, including both private-event exclusions. Live and frozen fingerprints match. The webhook route earns one green square. The existing runner and subscription reviews were refreshed using the repeated TypeScript comparisons in execution 04d3282c-1ba5-41df-b56e-28a58fed0c7c.
- Native preflight, inventory and matrix policy passed in execution 97ceec7b-3d01-4fe0-a68a-3e1cb252f340. Separate strict contract coverage remains blocked on 3,728 requirements in execution ae57d72c-9408-4cd7-a8d5-24ef82e6e559. The bundled agent-work declaration still requires unbound team-room delivery evidence. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 180. Reject embedded NUL in projectless team replies

- Rust fails projectless team delivery before saving an assistant activity or posting a room result when the provider reply includes an embedded NUL. The offline TypeScript route completed delivery and persisted that reply in execution c10bd85a-6074-483e-87a9-1b8e8cb7bfec. The existing TypeScript listener, webhook and team-delivery contract passed separately in execution b287ab86-618c-409b-b804-556bd49c4da6.
- All nine frozen binary cases passed in execution 69a12bf1-5c91-4bce-ad93-54a982e7c644, including both private-event exclusions. The team fixture uses separate hierarchies and selects an explicit model for each recipient. Both replies reached the offline stub, and the valid Unicode reply appeared in the room and thread activity. The review fingerprints matched the frozen and live inputs. The team message route earns one green square, and execution c48e0dc9-d9e2-47f0-a525-95bd8df7d6ff supplies the repeated TypeScript evidence for the three refreshed reviews.
- Native preflight passed in execution d526497f-6006-4496-aae8-3b8bdb618d15. Separate strict contract coverage remains blocked on 3,728 requirements in execution a52ece35-96db-4884-ae83-165e47c32e18. The bundled declaration remains pending in the contract harness. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 181. Cancel superseded projectless team replies

- While a projectless provider request is in flight, Rust rechecks the saved assignment and handoff authority every 500 ms. A change cancels the request, and the same check still runs inside the final write transaction. The offline TypeScript comparison delivered a reply generated for the previous persona after the saved persona changed in execution 67d98468-70ae-43d3-8cae-34ac0e4af2b1.
- All nine frozen binary cases passed in execution 4140a61c-a6df-4173-9ca4-d951b7deb6f9, including both private-event exclusions. The team fixture observed the stalled provider response disconnect without an assistant activity or room result, rejected an embedded NUL, and completed a current Unicode reply. Live and frozen fingerprints matched. All six TypeScript comparisons reproduced in execution 224b2f2e-6d1d-430b-899a-ac60e09ea7e0. The existing team route square and three related comparisons were refreshed.
- Native preflight and matrix policy passed in execution dcfe06ca-9ad5-45d2-8827-9ffdaef61d30, and inventory passed in execution f9e5837c-f11e-4cf9-9b05-4f66ee907c4f. The separate strict contract coverage check remains blocked on 3,728 requirements in execution addbabbe-ac8e-4d7e-85ba-9e7af3d4a5b5. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 182. Reject embedded NUL in responsibility peer questions

- Rust rejects the entire outcome before the write transaction if any peer question contains an embedded NUL. The offline TypeScript fixture confirmed that it stored the malformed question in a child work row in execution 75c3ab36-896e-4958-a9ab-d3d35221c756. That run also reproduced the six earlier TypeScript comparisons.
- The focused Rust contract passed in execution dfb75708-d00c-43bc-8fad-2b2ec1d12bdb. All nine frozen binary cases passed in execution 42eb7892-5fa3-40a2-8e21-a7af3e3de935, including both private-event exclusions. The responsibility fixture confirmed that the mixed batch leaves the previous result and checkpoint intact and stores no child work. The valid batch updates the parent and queues one Unicode question for an authorized peer. The runner and three related comparisons were refreshed, and the TypeScript agent-work source received partial review credit. The four existing green squares already cover these comparisons.
- Native preflight, inventory and matrix policy passed in execution 7f13ee63-818b-4bb5-82a6-b3f9fa180572. Separate strict contract coverage remains blocked on 3,728 requirements in execution 784fe00b-5bf6-402f-8423-83326722cc70. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 183. Reject malformed saved node connection settings

- The Rust node command rejects malformed JSON or invalid saved settings before selecting a gateway or using a credential. It reports a fixed diagnostic and leaves the saved file intact. The offline JavaScript helper returned the same result for a missing file and one with malformed JSON, and decoded valid settings in execution ea4dc83d-c780-4b98-8ba1-53ff07f9668c.
- All eight frozen cases passed in execution a3a2b820-a9f3-4364-a4b1-aed0ffd8e4d8, including both private-event exclusions. The node cases verified that malformed state leaves the file untouched and creates no node ID, while valid saved state reconnects without a bootstrap token. The unchanged terminal case passed separately with Bash and its library mounted read-only inside the offline container in execution e9d7205c-1ce8-4706-996e-4af75837bcd7. The terminal-state source received partial review credit. The all-green counter remains 27 of 1,297.
- Native preflight, inventory and matrix policy passed in execution e67a7daa-3956-4e3b-8cbf-e897f0293faa. The separate strict contract coverage check remains blocked on 3,728 requirements in execution e6acab18-9ed8-4a72-9cf7-ea2212c1b574. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 184. Reject ambiguous node sign-in tokens

- Rust rejects a sign-in response with repeated access-token fields using the existing invalid-token diagnostic. The offline JavaScript terminal sign-in selected the last token in execution bd29519d-a4ec-4f9f-a04d-792863a67b22. The focused Rust test rejected ordinary, identical and escaped duplicate fields and accepted one valid token alongside unrelated metadata in execution 3b90cb91-7937-401f-a970-b4be7e923c07.
- All eight frozen regressions passed with unchanged inputs in execution c2462d4f-5c20-4057-9e53-c7518bf3a3b7, including both private-event exclusions and the existing node credential and reconnect checks. The terminal authentication source is partially reviewed. The all-green counter remains 27 of 1,297.
- Native preflight passed in execution 4a464ddc-10ab-478f-9a9f-ed53722d3757. The separate strict contract coverage gate remains blocked on 3,728 requirements in execution 2d5960f8-8b00-4318-84a0-ed5cc9bc9eac. The managed gateway is active, and UTCP manual writes remain disabled.

### Cycle 185. Require a clear authority in node gateway URLs

- Rust checks the authority portion of an explicit gateway URL before normalization can discard an empty user-info marker or reinterpret a path as the host. It rejects both ambiguous forms before preparing node state and still accepts a valid path containing an at sign. The offline JavaScript terminal setup passed both ambiguous forms to the stubbed node runner in execution 3b5a9790-b941-4f03-a4ca-80b3e22af22e.
- The focused Rust test passed in execution 79f8c5ae-84d3-43ce-9b09-9c0d1f7d4af7. All eight isolated binary cases passed in execution 4628e79c-5069-4815-8f0e-824088a50fbb, including node admission, saved-state reconnect and both private-event exclusions. The Rust and JavaScript fingerprints matched. The terminal setup source received a partial review.
- Native preflight passed in execution 6aabd68c-aa1d-4d51-bc8c-555d854ec9e7. Separate strict contract coverage remains blocked on 3,728 requirements in execution 32c98241-88d8-4b0b-929f-bab6f8ebc012.

### Cycle 186. Require a JSON response for node sign-in

- Rust checks for one application/json content type before reading a successful sign-in response. The JavaScript terminal helper accepted the same valid token from both plain text and JSON in the offline comparison, execution e51e758b-396b-4160-9c01-f6364e9c10ed.
- Both focused Rust tests passed in execution e3610d0f-fe5a-433a-9d19-229dfb3e7569. The content-type check accepts JSON with optional parameters and rejects missing, non-JSON, and repeated headers. The token decoder still rejects duplicate access-token fields. All eight isolated binary cases passed with matching inputs in execution a448142e-b658-448b-b267-2c9718488bc0, including both private-event exclusions. The terminal authentication source review remains partial.
- Native preflight passed in execution d09b2928-dd5e-4b76-b5aa-8c3bec71032a. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution c33d922f-ef48-4885-81c7-8d99cfd67c22.

### Cycle 187. Reject repeated login credential fields

- Rust rejects repeated top-level username and password fields on password login before verifying credentials. In the offline TypeScript route, the last username or password was used and a session was issued in execution e2c5150a-e767-4d10-8150-eae11b345aa9.
- All 12 isolated Rust cases passed with matching inputs in execution 7b39ca5b-7d04-4e70-9978-640f47d26ec4. The login fixture confirmed HTTP 400 without a session cookie or access token for repeated fields, and verified that ordinary valid and invalid logins still return their expected responses. Both private-event exclusions passed without broadcast credit. The three Floorplan regressions that share the parser passed, and their TypeScript comparisons reproduced in execution 14f62c8c-f694-477b-b72c-798faa98c1f2. The login route earns one green square and the three Floorplan reviews were refreshed.
- Native preflight passed independently in execution ac74ba58-6829-4ca0-b31d-ad7288af9545. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 21504689-96b0-4f28-acdb-a77650c309ef. The managed gateway is active.

### Cycle 188. Validate the event at a sealed chat boundary

- Rust requires the native event at the stored handoff boundary to have a JSON object payload before it imports or replays history. The offline JavaScript switch supervisor sealed object, malformed and array payloads in execution 7b1e7a61-4d8f-4947-85f1-f7b67986a854. Its existing boundary and index test passed independently in execution a861239e-53c2-4685-a296-4a2f357fe814.
- All seven isolated binary cases passed with matching inputs in execution 32bfb02f-968a-47b5-a213-e3675232ce6f. Check and apply both rejected invalid envelopes without registering history, and a valid object allowed the original message to be imported intact. Both private-event exclusions passed. The switch supervisor received a partial source review for this handoff. The live proxy, backend lifecycle, backup and rollback still need verification.
- Native preflight passed independently in execution e50b2a09-7cff-44db-b2b3-0d5b816c16ce. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution 0487a29e-8fe0-4006-a11f-2e0ac6d359a9. The managed gateway is active.

### Cycle 189. Add opt-in browser approval to the Rust node command

- The Rust node command can request browser approval explicitly. It uses the authenticated owner decision and saves the node credential only after registration is acknowledged. It requires a JSON response and rejects the application/jsonp media type that the offline JavaScript helper accepted in execution 6811ed3c-68ae-468f-b3ad-15f0469ebf65.
- All 11 isolated binary cases passed with matching inputs in execution b4ea6ef7-871a-4d7f-8efb-12c4d4668eff. Approval and reconnect succeeded. Denial and local cancellation left no saved credentials. Both private-event exclusions and the existing node admission regressions passed. The nine JavaScript browser-approval tests and the public inventory check passed in execution 921039e9-f37d-4b1f-a5b3-2a4564a1f9ef. The helper received a partial source review. Saved terminal-chat approval checks, terminal-chat setup and legacy probe fallback still need Rust verification.
- Strict OpenSpec validation passed in execution 6811ed3c-68ae-468f-b3ad-15f0469ebf65. Native preflight and the matrix policy tests passed independently in execution a0db849d-4443-4427-ab18-b52d435c7041. The separate strict contract coverage audit remains blocked on 3,728 requirements in execution dd23be6c-4faa-4f86-8a52-b2878fedf44f.

### Cycle 190. Require a current paired owner for resource-worker discovery

- Rust's read-only worker list requires one-time consent and checks the current saved pairing for the signed-in owner. The offline TypeScript fixture listed an unpaired worker in execution 16f3eef5-cd8d-4938-9f02-06c86e253720.
- All ten offline binary regressions passed with stable inputs in execution 54c9424d-61e8-47a2-8218-ecb4e3deb4e0. A paired owner could list their worker after approval. An unpaired socket and a different user saw no worker, and deleting the stored credential hid the worker while its socket remained connected. Both private-event exclusions passed.
- Seven earlier TypeScript comparisons reproduced offline in execution 864ccc15-9d15-49b1-9066-7a51661394af. The existing private question snapshot regression was checked separately against the same frozen source in execution b5e7c498-2149-4a3f-a3fd-f8d594f3bbe8. The partial resource-worker source review covers listing. Status, job dispatch, result collection and background tracking still need native review.
- Strict OpenSpec, native preflight, inventory and matrix policy checks passed in execution 9625560d-9041-4ce0-8b8c-faa3d621b198. Separate strict contract coverage remains blocked on 3,728 requirements in execution 697c1664-e4bf-4664-a987-3a02fa2e2f9f.

### Cycle 191. Require a recognized event at the sealed chat boundary

- Rust's offline history importer accepts the existing message, stream, and terminal receipt kinds at the saved boundary. It rejects an unrecognized event kind with a JSON object payload before registering imported messages. The isolated JavaScript supervisor sealed all four kinds in execution d0346d12-ca19-4b2d-9ecd-176d68aa36b9.
- All nine isolated Rust cases passed in execution 3fd4249c-c11e-4b3c-b230-c9a7ff866f9d. The batch checked rejected event kinds and malformed and array payloads in both check and apply modes. It checked the three recognized event kinds and a successful apply. Both private-event exclusions were included. The supervisor source review remains partial.
- Strict OpenSpec validation and formatting passed. Native preflight, inventory and the four matrix policy tests passed in execution fb761043-8751-4ec0-b016-b327367bec7e. Separate strict contract coverage remains blocked on 3,728 requirements in execution 840f5edb-4d82-464c-8250-f275e6e30cb2. The managed gateway is active.

### Cycle 192. Reject ambiguous project and node choices before creating a session

- Rust rejects repeated top-level `projectId`, `projectPath` and `nodeId` fields on `POST /api/sessions` before writing either a project or a session. The isolated TypeScript route created a session using the last value for each repeated field in execution 303a22f5-4ee8-4f98-8221-6c1f33371ecc.
- All 13 frozen binary cases passed in execution d757e345-af5c-44b4-bcb6-c7fbeedea71d. Rust returned HTTP 400 even for equal values and an escaped key. Row counts stayed unchanged. A valid request created one session and one project. Ownership checks and both private-event exclusions passed. The five earlier comparisons affected by shared parser and route changes were repeated offline in execution 4ea79604-8a72-4430-abc5-4c6bdc32bd5a.
- Native preflight, inventory and the four matrix policy tests passed in execution 104774f0-b16c-45b6-832c-7c3742489d61. The separate strict contract check still blocks migration on 3,728 requirements in execution b8368c61-2a4a-46b8-8137-650959d85145.

### Cycle 193. Reject ambiguous project destinations when moving a chat

- The isolated TypeScript route used the last projectId, even with an escaped key, in execution d187cb78-7a96-4b2d-8e5f-90a7b99621bf. Rust checks the raw JSON before moving a chat. The regression reads the saved project after each request.
- The build queue timed out in execution c2528dc0-a176-4371-83a0-8957c638742d. The refreshed batch in 6b5d77f4-4ef2-49ff-aa50-45295b44b429 failed verification because the team delivery code changed after the snapshot. Neither run supports new credit. The offline TypeScript team fixtures still saved an embedded null character and delivered a reply after a persona change in execution 4db28a29-5dbb-48b6-aed5-bdded75d6b7f.
- Execution fd90cfd9-8a49-451b-9135-38a3a1d4e7ae regenerated and checked the inventory. Only ten chat.ts line references moved. All 22 inventory and matrix policy tests passed with 754 public mappings and both private exclusions. Native preflight flagged four changed skill selection references in ba7dce38-0f08-495d-b150-bde890571540. Separate strict contract coverage reported stale inputs and 3,728 pending requirements in c4273317-2cb4-4fff-be88-0b27b4bb3fcf.
- Execution c45dc275-2a65-4234-b23e-329e4ef6b136 failed the final comparison because the application, team routing and migration inputs changed. Execution 42cb4c9b-3992-4ff3-bda1-efc17daf2730 then timed out before compilation. An isolated mail build held the queue with four other commands waiting when inspected in d8432280-00f4-4680-81e3-d5ecec3f48cc.
- The twelve offline reference comparisons in ebf97126-cadf-49c5-bb9c-a05f58b36b94 and three in 3085866d-985c-4314-8506-39b7a5546cb0 reproduced the earlier behavior. Execution 5518b935-14c0-4040-a3c8-44a76b7a9edd passed both session OpenSpec validations but detected a stale matrix. Eleven reviews still need matching Rust evidence.
- The frozen move test rejected duplicate destinations, including an escaped key paired with null. Reading the chat confirmed the original project was intact. The single destination control succeeded. The fresh TypeScript comparison used the final value in execution 0efaad48-28db-42a5-bc19-8703159e199c. After the joint verification below, the checked matrix reached 30 of 1,298.

### Cycle 194. Reject repeated sharing decisions before changing member access

- In the offline TypeScript fixture, repeated sharing keys exposed a private chat to a project member. Reversing the choices with an escaped key revoked access. The single boolean control also succeeded in execution ebf97126-cadf-49c5-bb9c-a05f58b36b94.
- The Rust check is scoped to the session sharing route. The regression checks the stored choice and the member's access after each request. The sharing and move cases will use the same frozen build. Neither change earns credit before verification.
- The frozen Rust test rejected repeated choices in both directions and left member access unchanged. A single top-level choice still worked alongside nested metadata. The TypeScript replay in 0efaad48-28db-42a5-bc19-8703159e199c granted and revoked access according to the final field. Rechecking the matrix after this review gave 31 of 1,298.

### Cycle 195. Require the replacement desktop to register before listing it

- Each Rust list request required fresh owner consent. The original socket could update sharing. A replacement socket stayed hidden until it registered for file access, and terminal access stayed denied. The other account and the owner after credential removal saw no worker. In the isolated TypeScript comparison a3d06511-f250-40a3-927b-5f7020a840ad, the list used the old registration before the new socket registered.
- In execution 00b8469b-d4a2-41ac-bd96-6e8041b5ff7c, all 17 isolated cases and the private question snapshot passed. The wrapper failed its last check against two older hashes. Review found a terminal authentication probe and a notification snapshot change. Both were already in the tested build. Execution d09351b9-88b8-4bd4-9f58-dbd0045699e3 verified all 18 exact logs, executables, frozen inputs and live comparison files. It also ran the authenticated one-time approval regression and confirmed that the manual writer remains disabled. The offline consent, cancellation and ownership comparisons ran in 523a60fc-9ea1-4994-9c0b-699685642237.
- Execution 6e0cd562-813a-42a0-a46e-de47919c9450 checked 14 earlier comparisons and three new ones against the tested snapshot. Execution 2cb8924d-007b-4156-b800-96cf906226d1 regenerated and checked each cycle in order. All 32 of 1,298 green squares have current review inputs. The inventory check e303e763-9de1-47cd-8f77-b8b561bdfd04 preserved 754 public mappings. The two private checks keep chat.shutdown and resource.worker-changed off the socket and earn no broadcast credit.
- Native preflight in 3e6788b7-4008-442a-8e69-9699b6c55a9d identified three changed skill selection references. The separate strict contract audit in 50f8eb0a-9f08-472b-96be-85f389dd7493 reported 3,757 pending requirements after the inventory refresh. Migration remains blocked.

### Public and private test mappings · 2026-12-29

The matrix counts 754 public behaviors and two private WebSocket checks. The API inventory retains the original statuses. The recovery checkpoint and desktop notification must stay off the wire. The frozen batch `matrix-batch-vpum20qy` passed both exclusions and verified the current blueprint, health and export assets in the generated viewer. The matrix rejects conflicting evidence, and the inventory checks for new senders.

The reference inventory includes the worker skill module and its tests. The TypeScript suite and native run `cargo-runs/run-PcdF3A` cover the ranking fallback when a relevance score is required. The initial Rust test attempts for the new cases timed out before build admission. The gateway compiled with tests enabled, and the refreshed coverage audit accepted the inventory. Test execution and the separate replacement gates remain necessary.

### Cycle 196. Reject repeated fields in session updates

The offline TypeScript route used the last name, node, provider, model or reasoning effort. One request changed the title as a side effect. Rust checks the decoded fields before updating a session. The regression checks saved state and allows nested metadata. Execution 2e4d1f9b-2795-4ce2-9a7b-471002e2b21d timed out during admission. A separate node credential build held the queue. No Rust test ran in that attempt.

The address bar no longer makes a preview session request. Execution ba69076f-5758-4fbc-b94a-dbd16fd80d94 regenerated the inventory and verified that only that caller changed. The matrix check retained 23 of 1,298 green squares.

### Cycle 197. Validate legacy Git branch markers

Git marks current and linked branches with an asterisk and a plus sign. Rust now requires a recognized marker and lowercase hexadecimal revision, accepts the reference whitespace rules and skips empty worktree paths. The isolated TypeScript parser accepted an invented marker in execution 8195a8d7-58f7-4b71-a0e6-56722d548ecf. The paired-device regression includes both valid markers and the malformed row. The matrix stayed at 23 green pending the binary run.

### Cycle 198. Keep paired provider selection scoped to the owner

A move checks the signed-in user, destination and active device capabilities separately from local process availability. A foreign private account cannot become selectable when a device advertises its ID as a generic capability. The isolated TypeScript helper accepted that ID in e005ac94-fffd-47f0-81ce-e82f21c4023c. The new tests cover disposal, denied local launch, owner selection and a foreign account. Changes to the shared application made three more comparisons stale. The matrix showed 20 green.

### Cycle 199. Isolate offline command fixtures

The offline runner mounts checked, read-only command fixtures only for the exact cases that need them. Git stays separate from the Rust executables. Writable mounts still prohibit execution and containers have no network. The reconnect case uses a private home and one gateway. The streaming case waits for subscription and uses an advertised read-only tool in Ask mode. The terminal test measures the actual terminal dimensions.

Execution 0db366fd-02b3-49cc-99e5-ffce24e3e6be passed 24 runner and review tests. The review check reported 15 stale comparisons. The archived streaming probe in 8cc8c605-98c9-4a05-8372-4609fb559ace delivered deletion to the owner and no private frames to the other account. The fresh TypeScript replays in a974feca-7a82-484c-8ea7-0bd08afe2121 and 4fd55104-c43a-4f10-b90b-1ce1ee6cf2ba confirmed the reference results. Fresh Rust evidence is still required.

Execution cf550ca8-1885-42f6-bdc1-0b8c320039df regenerated and checked the matrix after each change. It preserved all 910 links, 754 public mappings and both private exclusions. The latest result was 17 of 1,298 green. Neither private event earns broadcast credit. Native preflight 44e60146-492e-4670-8ab6-72491d864fba reported three changed skill selection references. The separate strict contract check b59979b9-4d0e-44c7-bffb-022c7467617f found 3,758 pending requirements. Migration stays blocked and manual writes stay disabled.

The combined run 15bcc1c3-62da-438c-a73f-2c409282c9de timed out before compilation. A separate Cargo test held the shared build lock throughout admission. No case ran and none of the 15 stale comparisons received credit.

### Cycle 200. Give offline tests their expected private directories

Eight suites use directory names that differ from their binary names. The runner replaces each unused mount with the exact fixture path. It keeps the same mount count, private mode, size limit and execution restriction. The regression in 58cb1ae9-7dd6-4972-9b0f-41998f70d241 reproduced all eight failures. Execution 673793f3-62dc-46cb-ba58-b44f08e33e38 confirmed the directories accept data and refuse script execution.

### Cycle 201. Scope Git to local repository cases

Nine additional repository tests receive the verified read-only Git executable. The two existing worktree tests keep their original checks. In 583c27b6-3ab8-49a4-9413-943ff7c2dc86 all nine containers created local commits and worktrees. Four wrapper tests and a similar name had no Git. The archived plan binary passed ten isolated cases in fd042262-521e-471f-bcc2-c52d3e801ab6. This diagnostic uses an older gateway.

### Cycle 202. Keep the route test commands read-only

The graph index, simulated SSH and maintenance tests use the same script bytes as before. Each isolated test checks its exact path and compiled content. Execution 0881659e-5cf5-464b-8a0c-e55d37a5a547 verified graph extraction, simulated deployment output, maintenance failures and rejection of an unexpected secret or incorrect environment. The containers stayed offline and writable mounts still blocked execution.

### Cycle 203. Limit test trust to the credential check

Only the Ollama cloud verification case receives its read-only test certificate. Execution dcff7917-c4c4-48f5-90d5-3a403b29bacc confirmed the digest, denied access in a neighboring case and verified that the runner mounts no server identity or global trust override. All 27 runner and review regressions passed in the temporary copy. These fixture changes earn no comparison credit. Fresh binary verification remains pending.

Execution 83479039-0c5d-4403-b63a-4dc3d45647f6 regenerated and checked the matrix after each change. All four checks retained 17 of 1,298 green squares. The live runner passed 27 tests and the matrix passed five tests. Execution 2e1caad8-dc35-42db-a810-46821d5a298a verified the inventory. All 910 links, 754 public mappings and two private exclusions remain intact. Private events receive no broadcast credit.

Native preflight 57e8e371-5a49-4da2-99d8-52cb88679e47 flagged three changed routing and skill references. The separate strict contract check 21c2b624-8720-41f9-9f1a-f817fb38f8d9 reported 3,758 pending requirements. Migration stays blocked. Manual writes remain disabled.

Execution 2dd4ad7d-0fd7-4da4-ac3f-56e0d7bfce6c passed all ten focused tests. The UTCP checks covered the original owner's individual decision, expiry, cancellation and another stored-owner and snapshot check after acquiring the lock. The provider checks covered remote capability matching and denial of a local launch. Manual writes remain disabled.

### Cycle 204. Separate the registry check from node updates

In the isolated copy, the two commands named npm have different read-only paths. Execution c203104a-4be5-467a-9b7a-c4de7e87b824 matched the original byte order mark and version 0.2.20 and rejected six incorrect calls. The TypeScript route returned 401 to a guest and the current version to the owner in 2a2f96bc-8465-44ed-b314-ff19d6096f08. The Rust binary check is pending.

### Cycle 205. Reject conflicting reset requests before provider launch

The offline TypeScript route passed the last operation key and credit identifier to the simulated service in e03ae3dd-07f5-4c53-8477-ef4fc1e2c214. All four requests succeeded, including escaped duplicates after null values. The same execution confirmed the reference update inspector still accepts a linked runtime file.

The staged Rust change checks both decoded fields and tests that the simulated provider never starts on a duplicate. The nested control checks the actual parameters delivered to the provider. Execution 5f4c1942-f4b2-40d1-b977-751a443de500 verified the simulated provider command and isolation from the update test. Both gateway comparisons still require fresh binary evidence because they share a test file.

### Cycle 206. Separate installation from periodic version checks

The offline copy gives the installation test its own command pair. The periodic version case receives only the version probe. The first repeated preparation tried to overwrite a read-only command. The revised runner checks the source, staged bytes and permissions before reuse. Execution ad1c48f5-6a7b-4a4b-ade6-c1fcda4a9184 passed 28 checks and both disconnected command probes.

The patches remain separate from the running binary batch. Rehearsal 3f8e4b2c-af7c-4800-99c8-b2b301f28f3a regenerated and checked the matrix after each patch, passed the inventory and five matrix tests and preserved all 910 links, 754 public mappings and both private exclusions. The rehearsal counted 17, 16 and 16 green squares respectively. The shared update comparison lost freshness in the copy. No comparison credit was granted.

Native preflight 429d763c-ce94-44f8-8d2f-7f72f7ced3c4 still reports three changed routing and skill references. Separate strict coverage dcdbb971-7c36-4613-9fbf-0bfffd250154 reports 3,758 pending requirements. Migration stays blocked.

The live changes for cycles 204 through 206 landed after the prior run finished. Execution 870f328b-f87d-4716-817d-972453e44aa1 passed 87 of 90 cases. Node credentials, provider usage and secret requests failed. Three Rust files also changed during the run, so the results are diagnostic only. The first owner reference intercepted two background version checks. Execution a8bf7826-d3e5-46fa-8308-3cdeca530121 reran the owner and reset references in test mode with the network guard active. Both made zero fetch attempts. All four duplicate reset requests still reached the simulated provider.

### Cycle 207. Reject repeated installation choices

The offline TypeScript route invoked the simulated installer for both plain and escaped duplicates in 578360c1-8afb-47f5-8199-6486fe2c5645. Rust checks the decoded installId before launch. The regression checks for an absent command marker on rejection and verifies that a nested control still installs. Execution 80358b16-fdf1-450d-802c-507f193cf0f4 tested the read-only installation command and the restriction on executing writable files.

### Cycle 208. Reject repeated skill switches

The TypeScript route disabled the skill on both ambiguous requests in 822760ff-15a9-4a80-a8af-85308840ee60. Rust rejects repeated enabled fields, including an escaped name after null. The regression reads the saved record after rejection and still checks valid updates.

### Cycle 209. Create the GitHub App test identity offline

The test uses the isolated image's built-in Node crypto support. Execution 87765465-ed2b-4fa1-b6d5-0a5a5453102f generated two different ephemeral identities, verified a signature with the matching key and rejected it with the other key.

Execution 9949de69-8177-4bf8-b82d-957c7b7fa74f regenerated and checked the matrix after each of the six live changes. All 910 links, 754 public mappings and both private exclusions remained intact. The runner and review tests passed 28 checks and the matrix passed five. Inventory ba861bc5-3b3c-4958-92a0-d969de94355c passed. The tool mount and shared update test changed, leaving 15 of 1,298 green and 17 reviews needing new evidence. No private event receives broadcast credit.

Native preflight c7bdcf39-0cab-484e-9639-2887201ede23 found three changed routing and skill references. Separate strict coverage 6fa89458-586f-40bf-bb71-950543c63b66 found 3,758 pending requirements. Migration stays blocked and manual writes stay disabled.

### Cycle 210. Isolate Git consent commands

In a separate copy, the forge and fetch tests use read-only commands and store receipts in a private writable directory. Execution 1a2e79ee-d68e-435d-a515-728de26c72dc exercised both commands offline and checked the simulated owner token, destination and local fast-forward behavior.

### Cycle 211. Check both owners after node revocation

The staged regression checks exactly one account per user initially and both of each user's own accounts after creation and revocation. Each profile must use the fallback node name. The guarded TypeScript reference returned the same private account sets.

### Cycle 212. Verify the saved session before an empty refresh

The staged test checks the second user's single Ollama profile, clears that user's session through the authenticated route and verifies the API key remains. It retains the empty forced refresh check. The reference returned one profile before clearing and none afterward.

### Cycle 213. Check secret ownership before validating the answer

The reference returned 404 for both a missing request and another user's pending request. It returned 400 for an empty answer from the owner of a pending request. The staged tests check these exact responses and the outstanding request counts.

Rehearsal c32710c3-ab5d-40f6-a2b4-c45632d1b6ba checked the matrix after each of cycles 210 through 213 in a separate copy. An independent reminder test edit changed no mappings. All 910 links stayed identical, including both private exclusions. Inventory, 29 runner and review tests and five matrix checks passed. Each rehearsal retained 15 green squares. Live integration and fresh isolated binary runs are still required.

Execution 579f3aeb-397e-4612-9cd8-193fde639d82 tested floor plan status offline. TypeScript used the session folder when the path was absent and rejected a blank path. It made no fetch attempts. Execution 25c0cfc7-61ca-4c88-bb8d-f9d9e881e51a found a new SSH target check in the live tool route after the eight-case snapshot. That snapshot cannot establish fresh review evidence against the current files.

The next combined plan retains all 249 mapped binary cases, two supplemental cases and seven separate tests. Execution f0b40aa5-b0bb-4a1b-8c0c-64289a91e3cc confirmed the focused selection covers the three prior failures, both Git consent commands, the floor plan comparison and both private events. Six cases still need offline fixtures.

The eight-case run cbc76544-51c2-4f66-bde1-50ccf476738d exhausted the 900-second queue limit before compilation. The admission record in cycle-214 identifies the other build holding the lock. No test passed or failed in that run.

Cycles 210 through 213 are now in the working tree. Execution 5791e639-79da-4336-99ff-ea392ce3fc40 regenerated and checked each matrix, then stopped on a changed reminder test. Comparison 227685ae-be24-41a4-b1aa-bc88dfc4c781 found additional ownership checks there. The integration check retained that edit and verified the other test files and all 910 links against rehearsal.

### Cycle 214. Keep provider authentication commands out of writable storage

The two Agent Client Protocol tests now use separate, read-only commands for status and login. The login test records its results under the isolated gateway home. No command needs execute permission on writable storage.

Offline comparison f1f96d93-3f57-46d8-8432-6c697a9dcfcb matched the original six agent replies and four provider commands, rejected leaked gateway settings and confirmed that the private directory rejects execution. The runner and review suites passed 29 tests and the matrix passed five checks both before and after the provider change in 34fcb0ef-1a97-4d3c-8d49-13204f96e642. That execution stopped at its final checksum because paired tool tests changed concurrently. The live route retained its SSH check. Execution fb4963db-99c1-49b7-85e5-66e86fc91cb9 repeated the floor plan reference against the new inputs and reproduced the blank-root rejection with zero fetch attempts.

Inventory e2f59425-7d6b-4315-857d-08f7d96084ee passed with 754 public mappings and both private exclusions. The guarded 34-case selection includes both exclusions, the three prior failures and both provider cases. Execution 90aad0e7-9f15-4b1a-a4b7-fd8493611c35 checked the offline command plan for the seven separate tests and the private question snapshot. Four mapped tests still need fixtures for Git and browser operations.

Native preflight 252e42d1-5088-430a-8d3c-c8007eca0e82 passed for all 540 source paths after three concurrent ledger downgrades to partial. Only 317 have verified entries. Strict coverage 1131da19-d458-4de6-9f6b-4af51d208683 still reports 3,758 pending requirements. Review check a30a2303-5f0c-4485-bd75-238589a70d7c found 17 stale comparisons. The matrix remains at 15 of 1,298 green. The binary batch and review are outstanding. Private events receive no broadcast credit. Manual writes remain disabled and migration is blocked.

### Cycle 215. Bound the runtime for offline browser tests

The profile and preview cases use Python scripts to simulate a container engine. The staged runner gives each case only its own original script and read-only copies of the interpreter and selected libraries. Preview sockets use private, non-executable storage. The test container has no engine socket or external network access.

Execution 8e130711-9093-4740-8c00-6578aed2c1a8 reproduced the original profile status, full-capacity response and preview creation, inspection and removal. The scripts rejected leaked settings and port publishing. The runner rejected changes to the interpreter and two libraries. A separate rehearsal in 6c0ca36f-702e-46d0-bb59-20d858bb633a passed 30 runner and review tests and five matrix checks. It regenerated and checked the matrix with 754 public mappings, two private exclusions and 15 of 1,298 green squares. This verifies the fixture behavior only. The two exact browser binaries still need to run.

Execution fe4775bc-5f1f-4ed2-b2b6-0bbd0e763055 retained all 910 links. A concurrent reminder test edit adds rollback and privacy checks. The snapshot also predates work in reminder and plan services. None of the 17 stale comparisons refers to those edits. Execution f46314dc-1296-4042-a442-badaaf15252c checked the separate test selection against the frozen and live inputs. It does not certify the changed code.

Native preflight dfae2afd-3aec-4379-b15b-0124b3ab0464 passed for 540 paths. Strict coverage 99212c42-cd76-4558-8b57-8b3d630c9e30 still blocks migration with 3,758 pending requirements. Review check 38868f44-4ad6-4008-b8ae-1285b0aff4d3 still needs 17 fresh comparisons. No new credit was awarded. Manual writes remain disabled.

Inventory 2ff17ef2-867b-4a30-99ac-7df0bd0add64 and live regeneration and check 95c1910b-5ccf-428c-a44e-19c128b11205 passed. The 34-case job 895ed1d9-0693-4903-ac17-210d37dfc84f timed out before compilation. Execution 9f7af040-14ac-451b-aedd-90d0e305a85d recorded the competing Cargo holder and four waiters. Automatic approval review rejected the shared runner update. Execution ff3154cc-b6f7-476d-b3fe-5584903c7e12 confirmed the files remain unchanged. The browser patch and rehearsal evidence are in the cycle-215 artifact directory. Neither browser case receives execution credit.

For the next two pull request cases, d0b4b309-99b0-4ea1-8e86-6e87508efb1d checked that read-only copies of system Git can perform local push and fetch in the disconnected fixture. The stored branch contained the expected data. The test did not use a remote forge or change the project repository.

### Cycle 216. Keep pull request simulation commands read-only

The two staged pull request tests mount only their own Git and forge commands, with a private local repository and no external network. The first rehearsal caught two missing entries in the exact Git test list. A second attempt stopped when the shared runner changed. The new rehearsal preserves the concurrent voice, profile and plan test changes. The older cycle 215 browser patch predates those changes and should not be applied.

Execution 66b58bfa-7897-4683-a312-cab6cb242476 matched the original forge responses for both tests. It reproduced a real Git conflict, checked both sides and verified the selected content on the local branch. It also checked the pushed version and feature, the configured remote and the pull request before and after creation. Invalid requests, malformed commit IDs, substituted origins and execution in writable storage were denied. The 32 runner and review tests and five matrix checks passed in a disposable copy. The staged patch is in the cycle-216 evidence directory. These checks do not replace the two gateway binary tests.

Inventory 9dac989e-1e58-4076-aae2-bf673b8f6dbb passed. Native preflight f18d4d9a-8baf-4909-8a6a-1f0baebf1f23 passed for all 540 source paths. Strict coverage 00711de7-69f6-48f0-a04f-76767c0bf955 still reports 3,758 pending requirements. Review check 7d5826a9-ec22-4a59-9ba8-653150372427 found 17 stale comparisons. No credit was added. Manual writes remain disabled.

### Cycle 217. Reject a list of conflict choices before consent

The authenticated TypeScript route forwarded an array containing a valid side name to the simulated service even though the array specified no file. Anonymous and non-owner callers were denied. The owner’s valid file map reached the service and a map with an invalid side was rejected. Execution b839b5b2-112d-4789-b0e3-34f981fcba32 used the actual route and token verification in a disconnected container. It observed service dispatch only.

The staged Rust regression checks authentication and ownership first. It then expects a validation error for the owner, an empty consent queue and an unchanged branch. The existing preview, approval and selected file assertions remain in place. Rehearsal 2f058279-7ea5-4284-ac8e-06dbe4cc9a5f checked all 910 links, formatting, 32 runner and review tests and five matrix tests in a disposable copy. It did not execute the Rust binary.

Execution 92aa8ea2-da3a-4839-b742-f9f2abed8331 verified the cycle 216 live matrix. Selection check a9a4a7d2-1a4a-4367-846a-a283deddfa45 retained the 34 earlier cases and added both pull request cases. Both changes remain staged in the cycle evidence directories pending a fresh binary run. No review or migration credit was added.

A concurrent source review changed three of the 540 coverage entries. Checks d7565332-6a26-4940-95e1-33d36e193771 and a92db461-b0e5-43ec-a6e5-c3bda32fe2a0 checked the old and new ledger separately, matched the three live references and found the recorded test results. The source ledger now counts 320 verified entries. Inventory fc457e57-38c3-493a-9c81-6e31410d157d and native preflight 04e47c20-178f-4227-801e-ca51e34b2752 passed. Strict coverage f282b1ff-8bbd-41c4-9c7a-7936f0191677 still reports 3,758 pending requirements. Review check 2f9a5c7a-a177-4522-8251-32d1f06c1f8f found 17 stale comparisons. Migration stays blocked and manual writes stay disabled.

The earlier standalone job 0b914113-7bb8-4ed2-a1fb-b940223d4d60 timed out before compilation. Execution 0de7b6aa-c101-49f6-a9e5-11e87afe2b8e recorded the browser build holder and six waiting commands. Execution 1046fe08-ca11-4cb1-8318-9e0307aff5fc then applied the two pull request changes to the working tree, matched both rehearsed versions and regenerated and checked the matrix after each change. All 32 runner and review tests and five matrix checks passed. The two exact Rust binaries still need verification.

A concurrent change to the Floorplan route parser invalidated two comparisons. Review check c28566cd-459c-445a-9895-dee16302da4f now reports 19 stale comparisons. The live matrix has 13 of 1,298 green squares. Verification 1bae28ef-2b46-48c8-adb7-1e5c922fcae7 retained 754 public mappings, both private exclusions and 910 links, and expanded the selection to 38 cases. Execution 872b9dfa-5afa-495c-8ef5-c25d8db9a65e checked the separate selection plan only.

The old builder reference had two changed inputs. Fresh comparison d2824e9c-cb4f-485d-91c8-04f89d3c8cb6 reproduced the four-screen result for six pages with the current builder. The running refresh also consumed the second scan. Check 41bd72b7-4531-46cf-9ccd-dbc6f7d50049 matched 66 source and evidence digests. Both Rust comparisons remain pending.

The working tree passed inventory 0f5ba915-52b8-4207-847a-a949478d37e4 and native preflight ca69fdf8-6908-419b-b96b-3668795b00d5. Strict coverage 90104a73-9a0d-4ada-a75a-7ce7aa496c7f reports 1,025 verified declarations and 3,758 pending requirements. No migration or private broadcast credit was awarded.

### Cycle 218. Ignore copied test suites in failed Cargo output

A failing test printed a complete passing suite and the old report counted it as a pass for a missing binary. The offline reproduction c815ad6d-c799-46ad-add1-8a7751c6a919 showed the incorrect result. Strict OpenSpec validation passed in 7b744494-e923-443e-8c30-5f672084d1e8. Three new regressions failed on the old parser in d0e4de89-9314-4668-9791-bb31fb8afb36.

The parser now waits for the matching failure list and failed summary before accepting another suite. All eight focused tests passed in acffc86a-7279-493d-92d8-bcad28f04650. Replay a17ce237-7649-4b6f-9fb0-24a8cf5d9474 used saved browser profile test output and synthetic suite headings to check failure, nesting and recovery. These checks do not prove a gateway advantage or authenticate an arbitrary transcript.

All 95 inventory and matrix regressions passed in 69e8c38e-6767-49b8-a784-030f8cbc4449. Inventory a9052985-0128-4009-817c-7801879ee84f and link verification 76fe85a8-762c-44bc-bfca-7e84c3eeed26 retained 910 links, 754 public mappings and both private exclusions. Of the 249 mapped binary cases, 36 are in the earlier selection and 213 are outside it. Another seven use separate test targets. Neither private event receives broadcast credit.

Native preflight ae595b2b-9d78-40b0-8931-95708c6a5ddb passed. Strict coverage e380175d-565f-4816-b9ce-991187c98d5c still blocks migration with 3,758 pending requirements. Check d8af1892-df91-42d3-b66c-a913e3e964c3 found 20 stale reviews, including the thread stop comparison. Concurrent source changes prevent using the earlier snapshot as current evidence. Manual writes remain disabled.

### Cycle 219. Match the exact reviewed test to its interface

The public matrix accepted part of a test name, a match in a file path and a declaration from another file. Reproduction d1462b47-6274-44c6-b8fd-a2e61a0f32c5 used an in-memory copy of the login mapping. Strict OpenSpec validation b6e287eb-01b9-44ac-8c6b-f6df7a36340b passed. Four new tests failed on the old check in ea9208f5-3879-429b-bddb-6cf5b86350ea.

The revised check requires the file and test name to match one entry. Private events still need a separate exclusion test. All nine focused checks passed in 0821db40-4175-4b38-9145-0ad4500d74dd, and the isolated regeneration in 1155b3e5-b721-40f9-88be-c2e22fbdc74e passed eleven checks. The old and new generators produced identical pages from the same inputs, including the same eleven green entries.

Inventory cf16bb72-6616-4e2c-a7b5-969bee19761f passed. Check d9d39793-6976-48fa-b1b5-2eacdb61704c retained all 910 links, 754 public mappings and both private exclusions. The authenticated TypeScript meeting control returned filtered text in 1d8555e2-1fbf-4b8d-9d6b-93dca336b4c4. The reconnect control needed a local socket and passed in the disconnected container in 3b30f761-345b-4f9f-bfd2-ffd086d8bc72. Verification 9a360e8e-65a9-48a7-b508-2e397105a2ea checked the TypeScript outcomes. Concurrent changes to the meeting code and test require fresh Rust results.

Native preflight ab3eda73-4105-4933-9f48-65049117d508 passed. Strict coverage 06811ad4-08fe-45e9-8051-b09e6d90bafd reported 3,758 pending requirements and a new catalog test absent from the inventory. Isolated capture 7ddbdb38-fe58-45c9-9719-2858699b2575 preserved every earlier declaration and added one pending test. Review check e4082de3-b642-4fc0-bf5f-e3c0bc25b6be reported 21 stale comparisons. No credit was added. Manual writes remain disabled.

The guarded batch fac3c298-9198-4ee6-8f69-a031d9796b3e timed out before compilation. A release build held the queue with six commands waiting. The working tree passed 11 matrix and 90 inventory regressions in 449aedce-babe-4177-8203-a4ef96fc3c33. The catalog update arrived independently and matched the isolated capture byte for byte. Inventory validation 553e547a-5c54-41fe-8709-fb3438302dca passed. Native preflight 6a3ee8fd-9947-4e7f-b9be-90938bd46cc4 passed separately. Strict coverage dba73e86-e15f-4a61-ad83-05ddbb865e3a now reports 3,759 pending requirements, including the new catalog test. The regenerated matrix retains all 1,298 squares. Eleven comparisons remain current.

### Cycle 220. Bound memory when loading owner instructions

The TypeScript loader reads the whole file before trimming and slicing. Offline comparison a0b43ced-0f06-4e73-89da-4e2a8ea548f1 checked nine synthetic inputs with networking disabled. For 4 MiB of ASCII, the result was 12,013 UTF-16 units including the marker. The previous Rust conversion retained capacity for 5,592,408 units in 7baef473-d191-49ed-a584-895e1be41727.

The Rust reader now processes 8 KiB blocks and keeps the prefix needed for the prompt. It still reads to the end so a late failure discards the result. A one-byte read exposed a malformed sequence followed by valid text in 14ef7929-ecc8-4b7e-a8a7-820716092849. Only an incomplete sequence at the end of a block now carries over. Path selection, owner checks and prompt wording are unchanged.

Strict OpenSpec validation passed in 240379fc-74fd-46dd-92f5-ad8b1603a54b. All seven library tests passed in db9e352b-c745-4f83-ba35-59a9e992377c and again in isolated containers in 235f4734-ccc3-474c-84d6-a7ebc778c01a. These include the size regression, whitespace, UTF-16 boundaries and read errors. Asset validation 54f51a76-f786-45bb-9f23-b45bb2eb7122 matched all 13 resolvers.

The earlier batch b30b2087-2f74-49f5-a2cd-d3e42287534d expired before admission during serial contract testing. The project membership changes invalidated two comparisons. Regeneration 408043d5-275e-4c36-9fc1-fd1c0b27e510 retained 1,298 squares, nine green and none red. All 101 regressions passed in 7d67b65f-1662-4377-af25-1b3007a95c4e. Review check eba2cf7b-d4e4-475c-95b4-d429431f6aae found 23 stale reviews. No credit was added. Both private events remain excluded. Manual writes remain disabled.

Native preflight 72336a13-b39c-476f-b4b4-1a5178c0fdd9 and contract inventory d6654b2b-e156-4b71-9089-71b8cf250771 passed independently. Strict coverage 3872674a-bdea-404c-85d5-30f957ea072d blocks migration with 3,759 requirements pending. The prompt contract and authenticated binary remain separate checks.

Inventory check 3db79e38-7844-4887-91cc-676014d02c15 detected a changed keyword hint for the responsibility runner. Isolated regeneration 1c3dddd4-610a-4482-9b49-1a70edef0a01 narrowed the difference to that hint. After updating the generated files, the live check passed in dc24bc4b-631e-4350-bd2c-534ba5da46a2. Verification f0c281bf-61c0-445b-8dfe-5ee90b5aefda retained every link. A subsequent change strengthened the subscription fixture. Selection 770d50ae-5fe8-4ca0-9909-5b3b24fc3dfa matched all 910 links to the revised tests, including 754 public mappings and both private exclusions. Selection alone does not establish a pass.

### Matrix review recovery · 2026-12-29

The frozen Rust batch passed 22 exact cases in abc685a5-a80e-472c-940f-cc2a92371b80.
The nine separate binary cases passed on the same manifest and image in
2a6ca9fc-8b69-4b8d-b668-b64a7db6fb83. Verification matched 1,269 live inputs
and all 24 stale review input sets. The TypeScript reference batch passed 92 tests
in f127c7e8-4720-4f9c-bc76-1afea6e153d5. The isolated inventory check retained
754 public mappings and both private exclusions in db97adac-bb8d-45c8-936f-9778b5009204.

The reviewed update restored 18 entries, from 8 to 26 green out of 1,298, in
22d83a00-15e0-469f-82e1-811318c61278. Both private events retain their independent
exclusion tests. Six comparisons still need current TypeScript evidence: thread
stop, UTCP configured connections, meeting answers, the responsibility runner
and webhook, and team room messages. Existing review records were retained.

Native preflight aeb549bb-cb8a-4a8c-9fe5-d85f0918dbae flags the changed
persona tool reference. Separate contract coverage
021c3ade-a1c8-401f-8407-262fd76c1743 flags 12 changed sources and two outdated
case identifiers, with 3,759 pending requirements. Migration stays blocked.
Manual writes remain disabled.

### Live inventory and meeting reference · 2026-12-29

The API inventory check passed after refreshing client call-site and timer metadata in
586a9c1d-4ebc-430e-8c95-c0fc6356d74d. All 754 public mappings and both private
exclusion mappings match the prior inventory exactly.

The socket-denied TypeScript fixture 1b33c4a1-7a84-4c1b-849d-51cf20b7cb22 applied
migration 103 and still returned provider-filtered meeting text with HTTP 200.
The previous exact Rust binary case rejected the filtered answer with HTTP 502.
The current checkout differs from the frozen build inputs, so the meeting square
still needs fresh Rust evidence. A subsequent TypeScript route change also
made the stored chat.shutdown review stale. The review and its separate binary
exclusion mapping are retained. The gateway remains active, with manual writes disabled.

### Restore shutdown and meeting answer comparisons · 2026-12-29

The refreshed frozen batch 7ff481a9-d4eb-483d-880d-fb1d2f770782 passed all four
offline Rust binary cases with unchanged inputs. The socket-denied TypeScript
reference 55d67e84-0c8b-4f2a-863f-5fd7c26f3954 excluded both shutdown markers
during replay and selected both at startup. Rust queues only the marker for
the matching turn and passes the separate socket exclusion test.

The authenticated TypeScript reference b24d3c4c-b690-488b-b360-8cb877c13ca5
applied migration 104 and returned provider-filtered meeting text with HTTP
200. The Rust binary test returns HTTP 502 for the same provider outcome.
The recorded inputs of both comparisons match the live checkout. These
reviews restore two green squares. Both private events remain excluded
from broadcast credit.

Native preflight 0e4bfdf8-aff0-4324-a8ab-0050779caa21 flags changed worker
skills and persona tool references. Separate contract coverage
7e69d98f-a98e-4678-9296-178d105f7343 flags stale inventory and two missing
persona case identifiers. Migration stays blocked and manual writes stay disabled.

### Restore the thread Stop comparison · 2026-12-29

The in-memory TypeScript control 787d5fd0-6249-4b4c-9e63-743f5d693ff3 ran with
network sockets denied. A delayed Stop reply returned HTTP 200 and cleared a
newer recovery record. The isolated Rust binary case
b9174f31-c3e4-4b95-92b2-55c3f7f2165f returned HTTP 409, preserved that record,
and verified that a second Stop succeeded. The TypeScript control fingerprints
and all 7,605 frozen source fingerprints matched the live checkout before the
review was refreshed.

The worker-skills library runner stopped at Cargo artifact selection in
a01945e4-bff5-4af9-b921-8377c3f0a1cc, before any worker-skills test ran. Native
preflight and separate contract coverage remain migration blockers. Manual writes
remain disabled.

### Reverify the private shutdown checkpoint · 2026-12-29

The isolated Rust binary run e55a30eb-0354-439c-bf99-158b9b39a931 passed both
shutdown tests. Rust queues recovery once for the matching interrupted turn
and leaves the stale marker without a queued recovery. The in-memory
TypeScript control 55d67e84-0c8b-4f2a-863f-5fd7c26f3954 selects both markers.
All six shutdown review inputs match the frozen source, and the TypeScript
fixture fingerprints still match. Reviewed nine changes outside those inputs
in 0f53e233-f5e0-46ee-9d3e-26d057a6c3bf. They cover memory permissions, device
consent, paired terminal sizing, and test formatting. The binary replay and
socket checks still exclude the private marker. The review credits recovery
behavior while leaving broadcast coverage uncredited.

The isolated worker-skills retry 5dbb926f-7ae0-499d-8983-3d1ff335d576 passed all
four cases. Rust intersects thread skill pins with the persona allow-list.
The TypeScript control applies the thread pins after checking the persona.
Native preflight 587370ff-7c27-4827-8da3-900f5ef53678 still flags the worker-skills
and persona-tool references. Separate contract coverage
7ca947e2-2d03-4076-87f0-1ca57d9cdd1f flags stale inventory and two invalid persona
case IDs. Migration remains blocked and UTCP manual writes stay disabled.

### Reverify the local worker-change notification · 2026-12-29

Both offline Rust cases passed in 40d38d4f-5960-4619-aba6-c8b07946b12a.
The replacement desktop stayed out of the worker list until it registered for
file access. The owner still needed fresh list consent. Ordinary desktop
discovery worked, terminal access remained denied, and the worker-change
notification stayed off the gateway socket. The isolated TypeScript control
a3d06511-f250-40a3-927b-5f7020a840ad listed the replacement using the previous
connection’s registration. All six control inputs still match. The ten prior
review inputs and the desktop emitter and web listener match the frozen build.
The later device consent change only affects explicitly targeted requests.
Neither list request supplies a device target. This review credits worker-list
behavior while leaving broadcast coverage uncredited.

### Reverify the question ownership snapshot · 2026-12-29

The isolated Rust test c252b751-2a8a-4874-9f24-ef226efc2144 verified that a
signed-in user reconnecting to an accessible session receives their own
pending question. The internal question stays out of that snapshot and
remains cancellable by the service. The offline TypeScript control
ba22f183-8182-44a8-89cb-c3b813725fb8 included both questions and kept the
internal question cancellable. The Rust build and the 95 reference inputs
match the checkout. All seven review inputs were verified. The change to
application wiring concerns device discovery. The question snapshot wiring
continues to use the signed-in user's identity.

### Reverify the project activity audience · 2026-12-29

The isolated Rust binary execution 8785a97f-24d2-4f1e-ae7f-98c5e6ca49c3 sent
one activity event to the owner with a stored membership and one to the
current member. The outsider and revoked member received no activity. The
offline TypeScript control 77f2e351-59a7-4765-839f-2f029cf8329b sent two events
to the owner and one to the current member. It also excluded the outsider
and stopped sending to the revoked member. The saved source manifests and
all seven review inputs match the checkout. The application diff affects
device query wiring. The project activity sink still uses the same gateway
socket hub. Refreshed the activity comparison, the public event row, and
the Project Service source row from this one test pair.

### Reverify conflicting UTCP startup owners · 2026-12-29

The duplicate-owner test now sets the saved fixture to owner-only permissions
before boot. A permissive umask could previously make the gateway reject the
file before parsing and produce the same diagnostic. Offline Rust execution
92e68686-511d-4ea1-8745-5674c40ebca7 rejected the conflicting keys before
discovery and left the saved file unchanged. The TypeScript control
31676232-a337-4488-aa18-01058bd57413 loaded the last owner and left storage
untouched in five management denial cases. Both strict OpenSpec checks passed.

Rust execution 7fae8d9a-df18-48cc-9140-e675826172c7 also restored reviewed
tools for the valid saved owner and verified that one-time owner consent
leaves manual writes unavailable. The two Rust manifests differ only in the
duplicate-owner test. All nine review inputs match the verified run or the
unchanged TypeScript reference. The managed gateway was active.

### Reverify responsibility webhook event storage · 2026-12-29

The isolated Rust test now checks the event table immediately after rejected
deliveries and again after two valid deliveries. Execution
833666a0-cca4-45c9-b3b1-67db3870d424 verified HTTP 400 with zero stored events
for malformed identifiers and one stored event for two valid deliveries.
The offline TypeScript control f6b3db37-5a42-4fd6-ae13-0d3305f35e68 applied
migration 104 in memory. It still stored both malformed identifiers, and
SQLite's text length omitted their suffixes. All ten review inputs matched
the runs. Only the Rust test changed between the baseline and final Rust
builds. Strict OpenSpec validation passed in
caece913-0f15-4263-be97-fa9151d676d8. The managed gateway was active.

Native preflight eae8d408-abab-4c49-bfe6-3f35c3bcbbce flagged four changed
references. Separate strict contract coverage
09f69949-7363-4e33-ad15-ee36315acb71 reported stale inventory and two invalid
persona case IDs. Migration remains blocked.

Matrix execution f038b944-d40f-44f2-b9b6-84896c9e7001 passed at 29 of 1,298
green, with all 754 public mappings and both private exclusions. The shared
binary test file changed, so the subscription review now needs fresh evidence.
The responsibility runner and team-room reviews also remain stale.

### Reverify the subscription cache policy · 2026-12-29

Isolated Rust execution 51d90d60-4dbf-47d6-b2f7-b862ab591acc verified that
authenticated malformed and oversized subscription bodies both receive
HTTP 400 with `Cache-Control: no-store` and leave the subscription list
empty. Offline TypeScript execution bfd1b4b9-e5a2-4d9b-9ad0-8e371fbadc8a
returned 400 and 413 without that header and also left the list empty.
Both gateways set the header on a successful GET.

Execution 1875cb6a-40a7-488a-abcb-626d30f6ef9c matched all 7,613 frozen
inputs and all 11 TypeScript fixture inputs to the checkout. All eight
comparison inputs matched. Execution f493145d-44c1-416a-8d13-72de3c681990
regenerated and checked the matrix at 30 of 1,298 green, passed nine
matrix policy tests, and retained 754 public mappings and both private
exclusions. The separate fingerprint audit 492deb18-c632-4f86-88cc-dc61fbc602b6
still flags the responsibility runner and team-room comparisons as stale.

Native preflight still flags four changed references. Separate strict
contract coverage 6a5b75cd-92a8-4879-bf02-54c0a1f26ad6 failed on stale
inventory and two invalid persona parity claims. Migration remains blocked.

### Reverify the private responsibility runner · 2026-12-29

Isolated Rust execution 833666a0-cca4-45c9-b3b1-67db3870d424 verified that
the runner preserves the prior result, checkpoint and revision and queues
a retry for a provider refusal or an embedded NUL in a result, checkpoint
or peer question. Direct SQLite reads confirmed that none of those
responses created child work. A valid Unicode reply advanced the revision
and created one authorized peer question.

Offline TypeScript execution 95d6f276-d9b4-4bbd-ad09-7c73aa06ec2b applied
migration 104 in memory. The runner replaced its result and checkpoint on
refusal. The outcome storage accepted the malformed result, checkpoint and
peer question. SQLite text projection omitted the suffix for the malformed
result and checkpoint, and a byte check confirmed the stored peer question.

Execution daf7e2f0-6731-44cb-ab64-bc623b193f33 matched all 13 review inputs
and 12 reference inputs. Only the matrix reports and review log changed
relative to the frozen build. Matrix regeneration, inventory and nine
policy checks passed at 31 of 1,298 green. All 754 public mappings and both
private exclusions were retained. Audit 14f11210-8044-40b6-83b4-25fbe53e9382
leaves the team-room comparison as the only stale review.

Native preflight fbe61bd3-b185-4227-87df-24d31d171fb4 still flags four changed
references. The separate strict contract coverage result
6a5b75cd-92a8-4879-bf02-54c0a1f26ad6 remains blocked by stale inventory and
two invalid persona parity claims.

### Team-room delivery comparison refresh

The isolated Rust binary case (6a99877c-605e-48fa-890a-72966045ec86)
confirmed that a projectless reply containing an embedded NUL leaves no
assistant activity or room result. It also checked that changing the
stored persona closes a stalled provider response and that a valid
Unicode reply completes normally. The two offline TypeScript controls
(e9b9bfe0-8520-4a16-a197-394923b21121) completed delivery and stored the
malformed reply and the reply generated for the previous persona,
respectively. Both used in-memory databases and stubbed provider replies.

All 7,613 frozen inputs matched the checkout before the refresh. All 17
review inputs matched the passing evidence, including the six changed
fingerprints. Matrix and inventory verification, all nine policy tests,
and the review audit passed (3c61b3c4-9beb-41ea-8ece-d80cb5e211e9).
The matrix has 32 of 1,298 green squares, 754 public mappings, and both
private-event exclusions. No comparison reviews remain stale.

Native preflight and strict contract coverage remain separate migration
blockers. The reporting-line and Ask-mode parity declarations still
point to old persona test lines. Existing staged and unstaged contract
work was preserved.

### Memory-search source review refresh

The current TypeScript factories and profiles now declare memory search
as low risk with no default approval. The existing Rust declarations
match. All 11 memory-tool and 9 tool-profile contracts passed against
the actual TypeScript factories and complete ordered profile data in
offline execution 067cc4cd-a421-4407-9f06-b4c0590a1983. All 12 recorded
inputs matched. The first isolated run aborted in Bun because its
sandbox lacked a usable random device. The retry used a sandbox-local
device mount and kept networking disabled.

Refreshed only the two corresponding native reference fingerprints.
The matching policy earns no additional matrix credit.

Matrix regeneration, inventory, all nine policy tests and the review
audit passed (29501ea9-87ef-40c4-99b0-955d6b3ce7c0). The matrix records
32 of 1,298 green, 754 public mappings and both private-event exclusions.

Native preflight (ce0b99a0-d2ad-429e-80a2-8474f83214a1) still flags
worker skills and persona-agent tools. The separate strict coverage
audit (5c66219f-94f2-4376-bc1a-465d6bae1491) reports stale inventory,
two obsolete persona case IDs and 3,759 pending requirements. Both
persona cases depend on a shared creation helper whose inputs changed.
Review the changed helper before moving those declarations.

### Staged UTCP consent after directory replacement

A deterministic regression now holds the UTCP commit lock while an approved
owner waits, replaces the state directory, and puts an identical document at
the original path. Rust rejects the candidate under the lock and preserves
both documents. The warm runner passed all seven staged UTCP cases, including
the ownership, one-time consent and cancellation checks
(f79779cd-95a6-4ab9-b6f8-6502984d6c59).

The offline TypeScript control wrote to the replacement directory and
reached stub discovery. The two TypeScript sources and the retained
fixture matched their recorded fingerprints
(785d5272-bb6e-4416-87b7-322291a15e89). The isolated Rust binary batch
(cfc21a22-823b-4deb-ad26-51fa9da30892) confirmed that one-time consent
leaves the public UTCP writer unavailable and both private events stay
off the socket. The comparison covers the private staged path. It adds
zero public matrix credit.

Native preflight (5d02fcf0-572f-411c-befe-069e29e94765) still flags worker
skills and persona-agent tools. The separate strict contract coverage
audit (5da21583-0e50-4f0d-af3b-7de60a2bcb73) found stale inventory,
two obsolete persona test references and 3,759 pending requirements.

### Worker skill selection respects the saved persona scope

Added a Rust selector regression for a persona allowed calendar and
debugging but denied email. It verifies that empty pins load nothing,
explicit pins cannot widen the saved list, automatic selection excludes
email, and calendar remains available. The same email prompt selects
email when the persona allows all skills. All five worker skill tests
passed in the warm runner (ce397b0d-c5bb-4d54-9c3b-2d9ef8bfaba1).

The retained offline TypeScript control
(`.jait/artifacts/gateway-rust/worker-skill-auto-dddVUOMK/`) loaded email
outside the persona list through both explicit pins and automatic
selection. Empty pins and in-scope calendar selection behaved as
expected. All eleven recorded inputs matched the checkout.

The comparison covers the selector. The existing thread send binary
covers consent and concurrent turn admission. A binary comparison of
the saved skill scope is still needed for matrix credit. The worker
skill source remains flagged by native preflight, alongside persona-agent
tools (ab7ba283-b0ea-4055-8b4a-86cb32ed18e1). Separate strict contract
coverage (f7916e8a-0708-4de0-ae90-8a750a226636) reports stale inventory,
two obsolete persona case IDs and 3,759 pending requirements.

The isolated binary run (aaacc8bc-c762-430a-8929-6749b49bb39a)
passed both private-event exclusion tests. The thread-send consent
fixture reached the file tool start and timed out waiting for the
owner's consent event. The run also detected review inputs changing
during the build. The inventory refresh and matrix check
(af9bd942-dceb-46f5-95dd-6116a834c988) retained all 754 exact public
mappings and both private exclusions. All eleven matrix policy tests
passed. Five stale reviews lowered the verified total to 27 of 1,298
green squares. The selector comparison earned no matrix credit.

### Refresh the question reconnect snapshot comparison

The isolated Rust binary test (7f93e476-a23f-4f73-88dd-94304a11445d)
returned the signed-in user's pending question and omitted the internal
request from the reconnect snapshot. The internal request remained
cancelable. The offline TypeScript control returned both requests. Both
input manifests matched the checkout before the question service review
was refreshed. Evidence is in
`.jait/artifacts/gateway-rust/question-snapshot-current-94nS6GTK/`.

The inventory and regenerated matrix checks
(69329b79-7ffb-4d26-9b71-f18a5866bfa1) passed at 28 of 1,298 green
squares. All 754 public mappings and both private exclusions kept their
exact binary-test references. The review audit
(3c6e4e9f-280e-4de0-b3af-43337eead35e) flagged four other comparisons
with changed inputs. Those reviews earned no credit.

Native preflight (4be6423f-4161-4664-bb94-a4913368aa98) flagged team
handoff authority, worker skills, and persona-agent tools. The separate
strict contract audit (9fc4b570-7b35-4112-b1cf-481e7fac7afe) flagged
stale inventory, two obsolete persona case IDs, and 3,759 pending
requirements. Migration remains blocked.

### Refresh the paired-thread Stop comparison

The isolated Rust binary case (00da20b3-51ca-43af-970c-975fd75ca336)
returned HTTP 409 for a delayed Stop reply and preserved the replacement
recovery record. A subsequent Stop for that replacement returned HTTP
200. The offline TypeScript fixture (6de4ec56-a983-413b-9a1e-1d6cecaaea12)
returned HTTP 200 for the earlier reply and cleared the replacement.
The fixture ran with networking disabled and the required resolver
library mounted read-only. Evidence is in
`.jait/artifacts/gateway-rust/matrix-batch-m7xg4ll4/` and
`.jait/artifacts/gateway-rust/thread-stop-current-JanvWlFZ/`.

The five Stop review fingerprints matched the frozen Rust inputs and
the corresponding TypeScript inputs. Review refresh, matrix generation,
matrix and inventory checks, and whitespace validation passed
(68e7d167-0ed9-425b-b097-10a3c1a476c9). The matrix increased to 29 of
1,298 green. All 754 public mappings and both private-event exclusions
were retained. Migration remains blocked by the separately reported
native preflight and strict contract coverage failures.

### Refresh the persona subscription comparison

The isolated Rust binary case (5eb52f2d-be49-46de-b41a-a0c3925373a5)
returned HTTP 400 with `Cache-Control: no-store` for both malformed
and oversized authenticated subscription requests. The retained offline
TypeScript control omitted the header in both cases. The frozen manifest
matches the binary report in
`.jait/artifacts/gateway-rust/matrix-batch-kt9pw6oo/`. All eight
reviewed fingerprints matched the checkout and their respective evidence.
The reference log and input manifest are in
`.jait/artifacts/gateway-rust/subscription-refresh-UVmqUhAx/`.

Matrix generation, the matrix and inventory checks, and whitespace
validation passed (30c4ae40-276d-45f7-8407-c7cd638c0844). The matrix
rose to 30 of 1,298 green. All 754 public mappings and both private-event
exclusions were retained. Native preflight and strict contract coverage
remain separate migration blockers as recorded above.

### Evidence refresh for the responsibility webhook

The isolated Rust binary rejected webhook identifiers containing an embedded
NUL before storing an event. It also deduplicated repeated valid Unicode
deliveries. The retained offline TypeScript control stored both malformed
identifiers, and SQLite length omitted their suffixes. All ten reviewed
inputs matched the checkout and their respective evidence. The Rust execution
was 6741386b-d72c-4453-8a97-d64777841880, with the frozen batch report in
`.jait/artifacts/gateway-rust/matrix-batch-ngapv8ha/`. The TypeScript reference
log and input manifest are in
`.jait/artifacts/gateway-rust/responsibility-webhook-refresh-DmO2rItY/`.

Matrix generation, the matrix and inventory checks, and whitespace validation
passed in execution c1c3ed13-e918-4bc1-a5da-d132802ef0f7. The matrix rose to 31
of 1,298 green. The inventory retained all 754 public mappings and both private
exclusions.

### Evidence refresh for team-room messages

The isolated Rust binary case (9e5d9d12-d284-4a8a-a370-72d395ee99bd)
rejected replies containing an embedded NUL before storing assistant
activity or posting a room result, accepted valid Unicode, and canceled
the pending reply when the saved persona changed. In the corresponding
offline fixtures, TypeScript stored the reply containing an embedded NUL
and the reply produced for the previous persona
(ab3ea4f4-c95d-4eb2-8fd9-e1f17431d42f). The first TypeScript run stopped
at a missing local import. The successful replay mounted the tracked
module read-only, verified its hash, and kept networking disabled.

The frozen Rust report is in
`.jait/artifacts/gateway-rust/matrix-batch-kbwdtc60/`. The TypeScript logs
and input manifests are in
`.jait/artifacts/gateway-rust/team-room-refresh-YlNc9Psc/`. All 17 reviewed
inputs matched the checkout and their respective evidence.

Matrix generation, the matrix and inventory checks, the review audit,
and whitespace validation passed (35b32612-346e-4d9a-afa0-a5e4fed62a64).
The matrix reached 32 of 1,298 green. The inventory retained all 754
public mappings and both private-event exclusions.

### Legacy handoff regression on the creator-binding checkout

The isolated Rust binary case
`stored_team_handoff_authority_fences_thread_settings_and_turn_admission`
passed with unchanged inputs (8c6110bc-2e7e-4d7a-80c0-d99148434229).
It verifies the legacy supervised thread's saved settings and turn
admission. The agent-created thread comparison remains open. TypeScript
stores the assigned directory, while Rust stores the project root and
accepts canonical directories within it. The existing Rust saved-agent
test covers nested creation and an update outside the project. It has
no assertion for changing the assigned directory within the project.
The creator-binding changes are being handled in a separate chat.

The matrix consistency check reported stale generated HTML
(ab0d96d4-6248-4ee5-802c-8f6bc521690c). Regeneration uses the live source,
existing fingerprints, and existing inventory. This test adds no
comparative credit. Native preflight and strict contract coverage
remain separate migration blockers.

Regeneration and the matrix, inventory, and review checks passed
(2e88f66c-58b3-4393-8eb7-bc6685984897). The matrix remains at 32 of
1,298 green. The live inventory retains 756 rows, with 753 public
mappings and both private exclusions. The open public candidate is
`tool.approval-required`. The chat-only thread consent change removed
its old thread binary assertion. The current chat binary fixture
observes a streamed `approval_required` event and a WebSocket
`consent.required` event. Neither assertion establishes the old
candidate's WebSocket contract.

### Chat-only consent binary checkpoint

The isolated interactive chat case
`web_acp_chat_correlates_streamed_approval_with_owner_consent` passed.
The thread case
`acp_thread_permission_ignores_live_chat_mode_and_never_prompts`
failed its post-Stop transcript assertion
(6cb803ec-b2cf-4524-86f4-e1139c18588f). The fake provider emits
`ACP approved.` before entering its held state. The assertion expects
the transcript to omit that text in the held case. A fixture that holds
before emitting the text is needed to test late delivery after Stop.

The same run detected ten changed review fingerprints in
`runtime/application.rs` and `routes/threads.rs`. The current review
audit confirms the drift. Those reviews need fresh evidence. The
`tool.approval-required` socket candidate remains open. Interactive chat
evidence covers its stream event and the separate `consent.required`
socket event. This checkpoint grants no new green credit.

### Reverify comparisons after the chat-only consent change · 2026-12-29

All eight isolated binary cases passed against unchanged frozen inputs
(49f072a1-fb3e-4b8c-bcd1-1fb7c06def14). They included both private socket
exclusions. The separate Rust question snapshot passed against the same
source manifest (6f2fe7a3-667d-4d69-86f7-dc6c7faa63f6).

The network-disabled TypeScript replay sent two project activity events to
the owner and included the internal question in the reconnect snapshot
(29b776cb-370f-42f3-8d71-7defd156430b). Rust sent a single event and showed
the signed-in user only their own question. Both reference manifests match
the checkout. The retained Stop, shutdown, subscription, webhook, and
responsibility runner controls also match their saved manifests. Nine
comparative reviews were refreshed. The configured UTCP connections review
remains pending its matching TypeScript startup reference. The raw approval
event remains an open WebSocket candidate. Private exclusions carry no
broadcast credit.

The offline UTCP startup reference reproduced the last-owner selection
and all five management denials without creating a config file
(d0d86058-c49c-4221-bb68-ed48e4d6f243). The Rust binary rejected the repeated
owner before discovery and preserved the original file. The source and
fixture fingerprints match both runs. The tenth review is current.

Native preflight (b3768b14-62f0-4a63-8cd6-9bbdf52cc6e7) still flags three
changed references. Separate strict contract coverage
(7c067386-a9b5-4a7c-a8c1-5379e3a030b9) reports stale inventory and two
obsolete persona case IDs. The interface completeness checks still fail on
the raw approval-event candidate. Public manual writes remain disabled.

### Paired provider approval envelope checkpoint · 2026-12-29

The isolated Rust binary accepted a fixture approval inside an authenticated
paired node's `provider.event` after the owner granted agent access. The
owner's browser received the same payload nested in `session.event`. The
other signed-in account acknowledged a subsequent socket subscription
without receiving the approval. The owner saw no top-level
`tool.approval-required` frame (99e8afbe-3d1b-49d3-ba2c-272116f31efa).
The binary hash matched the prior frozen batch and the reviewed transport
sources matched the checkout.

The existing top-level candidate stays open. The nested envelope test
provides no broadcast credit. The interactive chat stream and its separate
consent notification remain covered by the existing binary fixture.

The network-disabled TypeScript chat reference passed its approval response
and `approval_required` stream assertions
(0b665e35-af03-4c4b-bbd1-058359e0fa50). It exercises interactive chat, while
the Rust envelope replay exercises paired-node relay. The two results do
not establish a top-level socket contract. Matrix regeneration, freshness,
inventory and review checks passed at 32 of 1,298 green
(ed75c45c-6b16-49a2-b55f-c8ca0d734079).

### Legacy worker skill scope at provider dispatch

The public persona save route normalized the submitted skill fields to an
unrestricted profile. That initial setup sent both skill instructions to
the fake provider. It did not exercise a stored restriction.

The corrected offline fixture used a private database to represent an
owner-bound legacy profile restricted to calendar and debugging. It
verified the stored profile through the authenticated list route before
dispatch. The frozen Rust binary sent calendar instructions on thread
start and send and withheld email instructions even though the thread
pinned email. Both instructions reached the fake provider on start and
send for the unrestricted control
(0684d49a-2066-4925-8f20-48a0c911e9fd).

The retained offline TypeScript selector replay loaded email alongside
calendar under the restricted profile. All eleven replay inputs matched
the checkout. Both TypeScript dispatch routes use that selector to build
the provider message. This checkpoint has a Rust binary capture and a
TypeScript selector replay. The named matrix test still covers thread
admission and consent. The supplemental fixture earns no new green credit.

### Thread timer inventory refresh · 2026-12-29

The API inventory preview found one shifted source location. The existing
thread completion loop moved from line 508 to 540. Its cancellation
condition and reviewed classification match the prior inventory. The
preview changed only that location in the JSON and Markdown inventory
(b37a8be3-ba11-43b3-955e-f403ed7ad605).

Matrix regeneration, matrix freshness, live API inventory and the review
audit passed (931bba41-6c5e-4c84-93af-484a6a0dda9a). The matrix has 32 of
1,298 green squares. The inventory retains 753 public mappings, both
private-event exclusions and one open interface.

The focused memory-search contract passed with the warm runner
(96d4c052-5fa9-44f6-b454-37bf59cc7223). Native preflight still flags
three changed references (c07f96d3-c167-4f5e-aeb7-0adbb79e7990). The
separate strict contract audit reports stale source inventory, two
obsolete persona parity IDs and 3,759 pending requirements
(f86b29dd-0039-4bc4-902e-8efcade9daed).

### Saved-agent assigned directory reference

The offline TypeScript fixture exercised the current creator-binding
function in a network namespace with a read-only filesystem. It allowed
the assigned canonical directory and denied a canonical sibling in the
same project and a different agent identity. The reference source,
database schema, and fixture fingerprints matched before and after the
run (6db91161-9362-44fe-b0d3-0863f00f4287).

The existing Rust saved-agent control covers creation in a nested
directory and rejects paths outside the project. Its assertion does
not cover changing an existing thread's assigned directory within the
project. Rust and TypeScript creator-binding edits are already in
progress in a separate chat. This reference result adds no green credit.

### Owner instruction integration verification

The offline TypeScript replay passed all nine cases with matching inputs
(45c90a1a-17b2-4730-a971-d41a12cc295e). Its loader reads the whole file
before trimming and truncating. For a 4 MiB ASCII input it returned the
same 12,013 UTF-16 units asserted by the Rust binary test.

Seven Rust prompt library tests and the prompt asset check passed
(10a7e90a-83ca-4f1a-972a-8fce4403994a). The first isolated run reused
an old prompt artifact and failed the retained-capacity assertion
(5d3659ad-5805-439f-adc2-1cc9d03ad107). Rebuilding the dependency with
identical source bytes passed both isolated cases
(2fc87fb7-da60-4a7f-a932-49ed3af6e063). The file reader kept capacity
within twice the prompt length, reloaded the selected path, and respected
its removal. The gateway refreshed owner and project instructions on
start and did not repeat them on follow-up turns.

All 12 network-disabled Rust and TypeScript prompt contract tests passed,
including instruction file selection, read errors, invalid UTF-8 and a
split UTF-16 surrogate (591316db-3d20-4ede-ada7-ef7ec035501b).
The pinned source and fixture hashes matched after verification.
The prompt registry source square records the memory advantage: Rust
scans fixed-size chunks and bounds the retained prefix, while TypeScript
reads the whole file before returning the same prefix. No interface
mapping or private-event exclusion changed.

### Stream matrix review source fingerprints

The two private-event binary checks passed in isolated containers
(d408410e-011c-4555-9c2b-1d2c92924281). The saved manifest hashes for
both integration suites and the shutdown fixture match the checkout.
The inventory retains both exclusions without public broadcast credit.

The review audit now hashes source inputs in 64 KiB reads through the
existing descriptor-based opener. A local 4 MiB fixture produced the
same clean and stale reports before and after the change, including
detection of a change to the last byte. Peak traced allocation fell
from 4,206,007 to 144,293 bytes (4c0ea9a3-635a-4b55-9fc5-0ac7c9276a46
and 2588df3c-a807-44d5-9e48-9382ab8bf0d4). All 32 Python tooling tests
passed. The two audit implementations produced identical reports and
fingerprints for all 129 current review inputs
(3b420401-834f-4f03-a013-7b95cf77c284).

Matrix regeneration, freshness, inventory and review checks passed
(9df6cb04-1564-4306-ad0b-d4b865176d8f). The audit improvement adds no
Rust-versus-TypeScript credit. The matrix remains at 33 of 1,298 green,
with 753 public mappings, both private exclusions and one open approval
event candidate.

Native preflight still flags three changed references
(f1c68abb-212d-4401-891b-209ab1b3fb84). The separate strict contract
coverage audit still flags stale records, two obsolete persona test IDs
and 3,759 pending requirements (18e35d03-ab34-4b82-ac53-c9f49d6be0a8).

### Seek maintenance history by job ID

The Rust maintenance list now uses a bound equality predicate for nonempty
job IDs, letting SQLite use the existing job index. The unfiltered list,
timestamp/ID ordering, limit and per-row authority checks retain their
existing behavior. Strict OpenSpec validation passed before the source edit
(a01db218-d6b6-49f1-901a-69b7dd0d575e).

The offline query fixture matched all 20 old and new results, including
timestamp ties. On a synthetic 50,001-row history with a sparse job filter,
the five-row query fell from 250,168 to 263 SQLite virtual-machine steps
(dab84b20-ac8c-41fa-a9b7-a543ac01302b). The TypeScript maintenance service
passed seven list and detail checks with sockets disabled and unchanged
inputs (3f7b3667-9dee-40dd-8dd6-30412a2e2c3e). TypeScript already uses a direct
job predicate, so this improvement earns no comparative green credit.

Native preflight separately reports three changed references
(b25bf64e-2880-43ab-943d-479a5bd34b36). Strict coverage reports stale
records, two obsolete persona test IDs, and 3,759 pending requirements
(c2e0b836-e0e5-43de-a6a3-d4ce2aecfb81).

Matrix regeneration, freshness, inventory and the review audit passed
(637d9665-befc-40fb-87ab-d1d440092d53). The matrix keeps 33 of 1,298
green squares, 753 public mappings, both private-event exclusions and one
open WebSocket candidate.

The fresh offline Rust run passed both maintenance binary cases, including
authentication and persisted list/detail reads with filtering and limits.
The runner confirmed unchanged inputs
(aaa18ea6-1ea2-4b5e-a7dd-dcfef4558f84).

Current matrix regeneration, freshness and inventory checks passed
(e0b42cbf-631f-42bb-81fa-3c141abaa1f7). The separate review audit in that
execution flags a changed Rust session-title input. The regenerated matrix
withholds that square pending a fresh review and reports 32 of 1,298 green,
753 public mappings, both private-event exclusions and one open WebSocket
candidate.

Native preflight still flags three changed reference sources
(1176f4c1-213d-4f31-82ca-2a0d1cb23085). The separate contract coverage
audit still flags stale records, two obsolete persona test IDs and
3,759 pending requirements (dde6d44b-c749-4bbb-8df9-4ed6245d56c3).

### Session title review refresh

The warm snapshot preparation first stopped because source changed during
copying (f3abc83b-be17-43fa-8b5f-40fbd86bdae9). A separate preparation passed
all eight isolation checks and froze 7,633 source files
(d665eb3e-9870-4f81-b108-85f7287784e1). Both isolated session-title cases passed
with unchanged inputs (79783b73-2438-43e7-8661-d4048e6ba10c,
`.jait/artifacts/gateway-rust/matrix-batch-y8k8vk8c/report.json`). The paired
case still skips the prompt and closes the temporary session when the owner
renames the chat during startup. The local case verifies the owner's provider
selection. All eight reviewed files and the local-route test matched the
tested snapshot. The four TypeScript files still match the offline comparison
that observed the extra prompt (180522a5-af67-4c1f-95c8-fce5c1328730).

The title square regained its existing credit. Matrix regeneration, freshness
and API inventory checks passed (60f83400-8c44-4761-8401-17c811fc9c67).
The same execution's review audit flags a separate changed reference for
the update-apply comparison, so the matrix total remains 32 of 1,298 green.
The inventory retains 753 public mappings, both private-event exclusions
and one open WebSocket candidate.

The two obsolete persona coverage identifiers still refer to the reporting-line
and Ask-mode tests. The translated cases are at lines 72 and 86, while the
current TypeScript declarations have moved to lines 84 and 98
(a4f72c3a-6f69-4523-97d4-df0bad4e1983, d5a22a28-7e42-4615-b022-e0f616d86ea8).
The staged inventory and in-progress fixtures need to agree before refreshing
those claims. Native preflight and strict contract coverage remain separate
migration blockers.

### Staged UTCP consent after gateway ownership changes

The private staging regression holds the commit lock while the authenticated
owner waits after granting one-time consent. The fixture changes only the
gateway owner. Under the lock, validation rejects the former owner, releases
the lock and leaves the saved manual unchanged. The warm Cargo run passed all
four selected unit tests covering gateway ownership, the stored manual,
cancellation and individual consent (31eb1a2d-1f51-4b04-9ec0-b4a05f9f1e5e).
The isolated library launcher had stopped during executable selection
(eafb8fda-6a6a-421f-ae53-02d7658cb634), so the retry used the documented Cargo
runtime mode.

The offline TypeScript control rejected a former owner at tool entry and
preserved the fixture manual. That control covers entry authorization. The
Rust regression exercises revocation after consent under the private commit
lock. Public manual writes remain disabled and this test earns no matrix credit.

### Refresh update staging and owner instruction comparisons

Both isolated binary tests and the snapshot audit passed in
d8907cb2-cf5b-431e-affc-624465bc1b3f. The eight update inputs and three
prompt inputs matched the verified snapshot. The earlier batch passed
the update test but rejected review drift after a separate prompt
notification test was added (96aa33b7-9b4d-4607-b499-383dc8bea141).

The source-matched JavaScript control accepted the linked staged runtime
entry (f63ed12c-a4bc-4881-8382-723d5b492304). The authenticated Rust
binary rejected it and cleaned up before activation. The unchanged
TypeScript prompt loader reads the whole source before returning its
prefix (45c90a1a-17b2-4730-a971-d41a12cc295e). The Rust binary retained
a bounded prefix and reloaded the selected path. The refreshed reviews
passed the audit, and matrix and inventory checks passed with 33 of
1,298 green, 753 public mappings, two private exclusions and one open
WebSocket candidate (fae6b57b-ba10-4b66-82f1-731e4446baeb).


### Verify reporting-line parity and approval delivery

The unchanged Rust-driven reporting-line contract passed against the
current shared persona schema (620e7118-f482-4faa-ba2d-da3e6d0d27a1).
The initial run resolved an older build of the shared package and
failed before checking reporting lines. The isolated Bun path override
loaded the checkout's schema without rebuilding shared package output.
The separate Ask-mode contract passed in the original run.

Both offline Rust binary cases passed from the same frozen inputs
(59f446e4-9c71-4833-b877-4880bd12f171). One verified reporting-line
validation and cleanup. The other verified authenticated owner consent
on WebSocket and the chat stream's approval event. The raw
`tool.approval-required` socket candidate still lacks a directional mapping.
The inventory retains both private exclusions. These checks add no
comparative matrix credit.

Native preflight still flags three changed references
(a68af29f-1ad9-4165-8936-69efeb239401). The independent strict contract
coverage audit still flags stale records, two obsolete persona test IDs
and 3,759 pending requirements (f4b68bda-99c5-426f-9947-c436fafb7e81).

### Verify the persona factory against the current shared package

The first Rust-owned factory comparison passed nine tests and failed
three when the TypeScript reference loaded an older build of the shared
package (2509477b-8b54-4d96-b82b-3f1e92373953). Rebuilding the current
shared package in a disposable copy and using the harness's Bun 1.4.0
launcher made all 12 tests pass (0d48ded1-9166-4413-ac42-ccc3bbebb1c5).
The copied gateway source and both reference drivers matched the working
files. The installed shared package and tracked fixtures were untouched.

An isolated SQLite check ran both definitions of migration 104. Each
normalized legacy selections and preserved owners, tasks, reporting links
and timestamps. Invalid JSON and non-object data were skipped, and running
the statement twice produced the same rows (1378ec93-c523-4a8f-bf0f-adcea412a8c4).
This checks the migration statements directly. Recording the new source
declaration still requires an end-to-end migration and ownership check.
The factory parity and SQL checks add no comparative green credit.

### Verify persona profile ownership after a database upgrade

The offline Rust binary upgraded a disposable schema 103 database, recorded
migration 104, and preserved both profiles' owners, tasks and timestamps.
Each owner signed in and could list only their own profile. The existing
reporting-line case also passed in the same frozen run
(bf42522d-e22a-4544-a2c6-e93255c09dbd).

The new regression uses the profiles-and-services startup harness. The
review audit found no stale fingerprints after moving it out of the
boot-services suite (f1d52823-b5d7-4fa4-983c-181949109221). Strict OpenSpec
validation passed (1f8c3e74-6558-4e72-922f-9510753597bb). The earlier offline
TypeScript and Rust SQL comparison showed the same normalization and
preservation, so this regression adds migration evidence without green
credit.

Matrix generation, the matrix check, the inventory check and the review
audit passed (1dfab01d-4f29-4c9b-a888-4ba2611ee1e2). The matrix has 33 of
1,298 green squares. The inventory retains 753 public mappings, two private
exclusions and one open WebSocket candidate.

### Verify browser-profile cache headers on rejected requests

The offline Rust binary returned 400 with `Cache-Control: no-store` for
malformed JSON and a body above its 64 KiB limit. The saved browser profile
state stayed the same. The persona upgrade regression passed in the same
frozen run (29c40dda-dde4-418b-8aec-ec7ded91f753). The oversized request
fixture used HTTP 100-continue to capture the early response reliably.

The offline TypeScript route used the gateway's configured 25 MiB body
limit. Fastify returned 400 for malformed JSON and 413 above that limit.
Both responses omitted the cache header, and the fixture state stayed the
same (f64ef206-c59a-4f11-8e4c-c01b4c97e9c7). The route body matched the
checkout and the review inputs matched the frozen Rust run.

The review grants credit to POST /api/browser-profiles. Matrix regeneration,
the matrix check, the interface inventory and the review audit passed
(610c226a-23f5-4e66-b917-dfbbb8d5a143). The matrix has 34 of 1,298 green
squares. The inventory retains 753 public mappings, two private exclusions
and one open WebSocket candidate.

Native preflight found three changed references (0afac1b4-bb33-4be9-a2f9-577b82240b51).
The separate strict contract coverage check found stale records, two
obsolete persona test IDs and 3,759 pending requirements
(d08a9e3d-35c7-4b23-8003-b5123aa8c734).

### Preserve creator bindings during thread updates

The isolated Rust binary saved a title edit and returned 403 when a combined
edit cleared the agent or selected a sibling directory with the same name
prefix. Database reads after each request confirmed the title, agent and
directory. The existing handoff admission case also passed
(ca35cbf2-6888-4687-b96c-f0a1f88b9d30).

The offline TypeScript binding helper accepted the original root and
rejected a cleared persona, the sibling and a nested directory
(36dab006-f066-4b22-b0ec-779984c746fb). Rust's binding predicate permits
canonical directories beneath the root. This comparison covers the helper
only. Leave the reference review open and award no new credit.

Matrix generation, the matrix check, inventory and review checks passed
(6b5f3334-1e86-4fce-9cbb-c9a6ca923491). There are 753 public mappings,
two private exclusions and one open interface. Native preflight still
flags three changed references (7d9b84b1-5975-47ff-a86c-e1f4ff025ba4).
Strict contract coverage separately reports 3,759 pending requirements
(38523d87-bdd1-43dd-a242-e5fa22d4d5fa).

### Revalidate a saved creator directory before a start

The offline TypeScript helpers accepted a nested selection and an intact
binding, then rejected a missing root and a root redirected to a sibling
(d79fc91e-22e2-477f-aeae-54c85eb2f390). The two source hashes matched
the checkout. TypeScript records the selected directory as the child root
in thread-tools.ts. Rust passes the original creator grant alongside the
selected directory in thread_tools.rs. The nested binding difference
remains open.

Native preflight still found three changed references
(b227dad9-638d-4ae0-bb8f-5df856099964). The separate strict coverage
check found 1,023 verified declarations and 3,759 pending requirements
(de89303a-2bc6-4756-b432-244677c4f720).

Both offline binary cases passed with unchanged inputs
(5c1d73ae-60bc-4ae7-b7ee-854f75d16ccc). The intact project reached
the supervised handoff denial. Redirecting it to a sibling blocked edits
with 403 and hid the thread on start with 404. Restoring the directory
returned 403 on start. Title, directory and status stayed unchanged.
Matrix generation, the matrix check, inventory and review checks passed
(98a614bb-1ba0-46d8-baaf-781c3d93b795). The 753 public mappings, two
private exclusions and one open interface remain. Both implementations
reject redirection, so the count stays at 34 of 1,298 green.

### Archive a chat while an approved manual waits for the lock

The offline TypeScript managementError helper accepted the same owner
and session identifiers with either status value. It rejected a different
owner and a missing session for both values
(56554da3-fa16-401d-aaf6-c4dc6a03fbf1). The source hash matched the
checkout. This checks only tool entry and cannot establish how the full
gateway treats an archived chat. No comparative credit is claimed.

The Rust fixture archives exactly one active session after one-time
consent while holding the document lock. It keeps both owners and the
manual unchanged. The frozen staging source matched the checkout.
Native preflight still flags three changed files
(dff8fa24-98d8-44af-944b-a4e8a7abede2).

All nine warm owner-consent tests passed
(83d2e3b1-4e66-47be-9e84-02bd8142704d). The archived session failed
validation under the lock. The lock was released and the manual file
remained byte-for-byte unchanged. Matrix regeneration, inventory and
review checks passed (a40eb67c-50b9-4728-a943-6b828c22f548). The count
remains 34 of 1,298 green. The 753 public mappings and both private
exclusions remain intact. The open candidate is `tool.approval-required`.
Strict contract coverage separately failed on stale inventory
(d991ac0f-0b6e-4c25-b3ab-3828ad607d63).

Both offline binary cases passed with unchanged inputs
(27e6119b-2096-43af-ab81-d1fa719fd3dd). After the owner approved once,
the gateway still returned `Unknown tool: utcp.add_manual`. The pending
queue emptied, the file stayed unchanged and the discovery listener
received no connection. The second case rejected a repeated owner
before discovery.

### Check pinned worker skills in the outgoing model request

The current TypeScript selector loaded email despite a saved persona
list limited to calendar and debugging. It loaded both email and calendar
for explicit pins and matched email automatically for an inbox request.
The offline selector control passed with all eleven inputs unchanged
(45a8608a-9bb3-4e29-a87c-ecedc90fcf06).

The Rust binary fixture uses synthetic instructions for both bundled IDs
and a loopback model. An unrestricted worker provides a positive control
for both instructions. This compares explicit pins only. Native preflight
still flags worker skills, team handoff authority and persona agent tools
(a5bdd3e7-a492-4f63-a0df-4fc8a07dbaaf). The changed selector behavior
precludes a simple update of the stored reference hash.

The matched control used the same two synthetic skill files, saved agent
lists, pins and follow-up text as the Rust test. Both TypeScript blocks
contained calendar and email (0bbdb619-579b-4917-a99e-d0bd2562c571).
The start route passes that block to the provider through workerTurn.
This measured the selector and inspected the route in source. It did
not run a TypeScript provider.

In worker_pins_preserve_saved_persona_scope the restricted model request
contained only the calendar marker. The unrestricted request contained
both. The saved model and display metadata regression also passed
(d511e188-7368-4258-bbf1-18cd8760ddfa). The frozen route, skill selector
and test matched the checkout. Strict OpenSpec validation passed
(532b5222-aafb-4c23-bec8-86136b4162f1).

Matrix generation, freshness, inventory and review checks passed
(329d734b-9ad8-43fb-b0f6-c86284d32ce9). The count remains 34 of 1,298
with 753 public mappings, two private exclusions and one open candidate.
No new route credit was applied. Strict contract coverage separately
reported stale inventory, two invalid persona case references and
3,759 pending requirements (ec44618a-74ea-4f76-a046-aacaadb4452e).

### Stored agent diagnostics on profile reads

The offline TypeScript service returned the stored task count of 99,
stale live state and embedded history in its list. Its separate history
lookup respected ownership and returned the newest ten checks
(a1bcdc96-cd64-4f6e-8b26-c3c59ae26f8e). Rust now removes all three
runtime fields from stored profiles on service reads without rewriting
the saved JSON. The HTTP handler has its own decoder, so this comparison
earns no HTTP credit.

The first run included a real startup outcome in the ten newest checks.
Seeding after both startup outcomes kept the exact ordering assertion.
Both offline tests passed, including authenticated histories for two
owners and the migration regression (d8cd9140-d25d-45ec-b9e4-c95681cd613d).
The frozen service, route and fixture matched the checkout
(422099c8-5172-4c80-8057-417054ad3bc1).

Native preflight flagged changed team handoff authority, worker skills
and persona tool references (0f244b26-7bd2-45a4-8aed-f99701f1b70f).
Strict contract coverage separately failed on stale inventory
(6f83dc3b-a064-459e-9736-6677df4a4e84). Migration remains blocked.

A separate authenticated Fastify replay returned the stored history
marker 99 for both accounts (f3014028-f57f-477a-a6bf-eee0489cbee2).
The Rust HTTP fixture returned checks 11 through 2 for each account.
The history test is outside the GET /api/persona-agents evidence mapping,
so this comparison receives no new credit. Strict OpenSpec validation
passed separately (5d04cad6-192e-4a75-b396-64616acde986).

The matrix refresh and check retained 753 public mappings, both private
exclusions and one open candidate (45542d6b-373a-4cf2-805e-6c94e8ce45e9).
The review audit failed on seven changed application.rs fingerprints.
The regenerated matrix counts 27 of 1,298 squares as green.

### Recheck seven comparisons after runtime wiring changed

Six isolated Rust cases passed on the same frozen inputs
(e43679db-5361-4e86-8d50-44c4a9612117). The cases include both private
event exclusions. Neither exclusion gives broadcast credit.

Five changed files invalidated the earlier activity control manifest.
The new network-disabled runs used fresh manifests under
`.jait/artifacts/gateway-rust/runtime-recheck-OboXzXum/`.

- TypeScript sent two activity events to the owner and one to the member.
  The outsider and revoked member received none. The reconnect snapshot
  included the internal question (0b2d72b0-5f60-48ce-bc40-4e6a27b53a95).
  Rust sent one event per eligible client.
- TypeScript selected both shutdown markers for recovery and excluded both
  from replay. Rust recovered only the matching turn. TypeScript loaded
  the last saved owner, while Rust rejected the conflicting ownership
  before discovery (b2ec8d53-81a7-4052-90ff-9ca0fbc2df25).
- TypeScript accepted a refusal as a replacement result and checkpoint,
  and stored embedded NULs in results, checkpoints and peer questions
  (acacd877-86d7-4bb4-879f-137ac557e76b). Rust preserved the previous
  result and checkpoint and scheduled a retry.

The isolated Rust reconnect test kept the internal question out of the
owner's snapshot (bb891f3a-75cf-4124-9c1a-40e87762f359). Its source
manifest matched the six-case batch. All seven comparisons matched the
checkout and the offline controls (645d04ef-fe5a-42d5-b525-a8084b5a457d).
Only the runtime fingerprints and Rust execution references changed.

Matrix regeneration, the consistency check and the review audit passed
(653d0aa2-cf31-4050-b0aa-fd8a16e1daef). This restores 34 of 1,298 green
squares with 753 public mappings, two private exclusions and one open
candidate. Native preflight still flags three changed references
(9c6a9373-42e1-4cf8-aa36-c5e6a1511ea1). Contract coverage separately
reports 3,759 pending requirements (c4e52597-47dc-472e-ae14-83911d393573).
Migration remains blocked.

### Live check history on the authenticated agent list

The mapped GET /api/persona-agents regression now seeds twelve owner checks,
a newer check from another account and stale profile history. Rust returned
checks 11 through 2 in order. The other account saw no profile
(77fbbd00-f3fe-43b4-a5fd-ce403e6176f3). The offline TypeScript route returned
the saved entry 99 even though its history query returned checks 11 through 2
(c774b0f4-f78b-4056-92ad-ed5e958dc494). Both routes hid the profile from
the other account. Only the history difference earns credit.

The six reviewed files matched the frozen manifest and the checkout.
Generation and consistency passed, but the audit flagged a changed team
message service (9ff2d086-da58-4205-b855-0470b57d26f1). The agent list
gained one square and team delivery lost one, leaving 34 of 1,298 green.

The inventory check still fails on tool.approval-required
(f7aef492-560b-499f-9a0e-8256e1aabfab). There are 753 public mappings
and two private exclusions. Native preflight flagged three changed references
(bf56c990-e81d-48b7-b90b-477f03bc9900). Separate contract coverage failed
with stale inventory, unsupported parity claims and 3,759 pending requirements
(0feffb1a-3567-4ff4-b991-2b0969bcfaed). Migration remains blocked.

### Recheck of private team replies

The offline Rust binary rejected the embedded NUL and cancelled the response
after the saved persona changed (9cc71839-6698-45d1-9547-a6d93f79c0cf).
The offline TypeScript controls saved both replies. The matching matrix-local
report, case log and all 17 reviewed files passed verification
(11b00cda-96e3-404d-89cd-9642439c009f). Only the team service fingerprint
and the supporting execution changed in the review. Public manual writes
remain disabled.

Generation, consistency and the review audit passed with 35 of 1,298 green
(1e5346d3-5a10-44f5-9ab1-72c295e9acac). The 753 public mappings and two
private exclusions are unchanged. The raw approval event remains open.

### Staged UTCP approval during an active chat transfer

Four offline binary cases passed against unchanged inputs
(cc270890-2197-46b3-bb5c-bd4948b0ad3a). One-time consent did not expose
the public manual writer. Duplicate ownership stopped discovery. The
shutdown and worker-change checks kept both private events off the socket.
The TypeScript entry check alone cannot establish behavior at commit time
(99eb9a9f-1a45-4449-a1d8-13b101d3e52c). No new comparison earns credit.

The live scan counted 464 client calls against 466 recorded. All inventory
rows matched (48abd4ae-dc61-41ea-803f-f84035adf415). The protected mapping
check still fails at 755 of 756 because tool.approval-required lacks a
standalone mapping (c0c0b974-d7dc-4220-897c-ffb7f9acf778). Native preflight
flagged three changed references (e7186654-cd30-4218-b037-0a36f5125f7e).
Contract coverage failed separately with 3,759 requirements pending
(c19e8e8a-1faa-4bbe-b520-33d72f682127). Migration remains blocked.

The batch could not identify its executable. The direct warm runner passed
all ten staged consent tests (b298e4fb-3978-424f-9413-6af6c058205e).
After the active chat moved to another user, validation rejected the
approved candidate under the lock even though gateway ownership was
unchanged. The lock was released and the saved bytes matched. Matrix
generation, consistency and review checks passed at 35 of 1,298 green
(64223755-5c65-4645-aaed-04bda63f1c89).

### Prevent caching of GitHub App connection lists

The offline TypeScript replay (0fbd4579-33b2-453b-8a42-479c0591056b)
rejected anonymous access and omitted Cache-Control on both successful
owner lists. Rust sent no-store before and after registration, preserving
the configured count and agent identity. Both isolated binary cases passed
(a02a0e70-1dac-452e-925e-94a53eef4089). All five reviewed files matched
the frozen snapshot, including both TypeScript replay inputs.

Native preflight flagged three changed references
(a2d313a2-3a3f-4be9-8dd6-3a3b580ed21a). Strict contract coverage separately
rejected stale inventory and unsupported parity claims
(5aaebf1b-2208-460a-bf86-0fd4aff683cf). Migration remains blocked.

The separate agent-history rerun passed (19ddc11d-310a-43d1-9c3d-e8cd31ccbffb).
All six files matched the snapshot. Only the test file had changed since
the earlier comparison. Matrix generation, consistency and review checks
passed at 36 of 1,298 green (06ed46b1-d53e-4aea-b9e6-1506ef4e4dfc).
Both private exclusions remain in place. The standalone approval event
still lacks a mapping.

### Prevent caching of GitHub App intake reads

The offline TypeScript replay (6488a91b-e3d3-41e6-9df4-31967e54d617)
denied anonymous and cross-owner reads but omitted Cache-Control on
both empty and populated owner responses. Rust sent no-store in both
states, preserved the rules and delivery decision, and returned 404
to a different owner. Both offline GitHub cases passed in
47ec57f1-acbf-4fa0-98b1-a65a7f5ef8fa. All five reviewed files matched
the frozen run, including the unchanged TypeScript replay inputs.
The same run reverified the connection list after the shared edits.

Native preflight flagged team handoff authority and persona agent tools
(50fbf870-b076-457c-95dc-8f1c0812c652). Strict contract coverage separately
rejected stale inventory and unsupported claims
(04352073-c595-4f15-8e10-4413b8f6b275). Migration remains blocked.

Matrix generation, consistency and review checks passed at 37 of 1,298
green (524daf07-ef54-4481-bd52-bc2e7802bec2). Both private exclusions
remain intact. The standalone approval event remains unmapped.

### Prevent caching of GitHub App ownership denials

Rust now sends no-store when another owner requests GitHub App details
or intake. Both routes preserve the 404 and exact agent_not_found body.
The detail tests also verify no-store and the webhook secret availability
flag before and after configuration. The offline TypeScript detail replay
(a280ac96-8909-4144-b998-3c33dd4194c8) omitted Cache-Control in both
owner states and on the cross-owner 404.

Both isolated cases passed (cf94a7dc-71ad-4608-ae6e-246b01d0d5c9).
All five files matched the frozen run. The same cases reverified list
and intake against unchanged TypeScript inputs.

Native preflight flagged team handoff authority and persona agent tools
(db191dc2-81b9-41ad-8331-e1c49a875fe8). Strict coverage separately failed
on stale inventory and unsupported claims (369171f4-b58c-458d-9853-1ec658690ddd).
Migration remains blocked. Public manual writes remain disabled.

Matrix generation, consistency and review checks passed at 38 of 1,298
green (676b6e62-fe88-42c2-b07e-065772809544). Both private exclusions
remain intact. The standalone approval event remains unmapped.

### Protect GitHub App setup state from caching

Rust sends no-store on successful setup. The owner used the returned
state in the mock callback and received the expected redirect. Anonymous,
cross-owner and blank-name requests returned 401, 404 and 400 respectively
without a manifest or state. The offline TypeScript replay returned state
without a cache directive and rejected the same three requests before
calling setup (11ddf8bf-5c0e-4eb7-8e37-106e0a63c219).

Both isolated cases passed (7fcc3a00-51a4-45ba-ba1c-f0a23ec6b0f0).
All five reviewed files matched the frozen run. The list, intake and
detail assertions passed again against unchanged TypeScript inputs.

Native preflight matched all 540 entries (2e0dfc06-01fb-46b5-b580-310302bc6c2a).
Strict contract coverage separately failed on stale inventory and unsupported
parity claims (b4045a57-61f0-4388-9c1c-73aed0f6888b). Migration remains
blocked and public manual writes remain disabled.

Generation, consistency and review checks passed at 39 of 1,298 green
(370130a7-bda8-49f1-8d7a-76da5d04753b). The matrix retains 753 public
mappings and both private exclusions. One interface remains open.

### Stop session replay before malformed provider approvals

The offline TypeScript replay loop emitted raw payloads for missing,
numeric and whitespace-only request IDs (4e4c98dc-1baf-4ceb-8383-6d75afd253f5).
The Rust HTTP stream delivered the preceding valid approval at cursor 1,
then only replay_required. A different owner received 404 without fixture
data. The isolated session test passed (e576a253-5f85-43e1-909e-e75ab8ed7fbb).
All four reviewed files matched the frozen run. This comparison covers
GET /api/sessions/:sessionId/events only. The standalone socket event
remains open.

Native preflight matched all 540 entries (eb17935a-2bf4-4381-9e77-df8fae7dc0de).
Contract coverage separately failed on stale inventory and unsupported
claims (40d1f7bf-f154-4be7-a54d-2c10635deefd). Migration remains blocked.
Public manual writes remain disabled.

After restoring the frozen documentation to its manifest, the checkout
matrix and review audit passed (e5cea620-9d35-4653-81cb-7c326a1b169a).
The matrix has 40 of 1,298 green squares, 753 public mappings and both
private exclusions. Only the HTTP session stream gained credit.

### Recheck the execution node after manual consent

The isolated public binary denied utcp.add_manual after one-time owner
approval, preserved the saved bytes and made no discovery connection
(4905b5d4-88e6-4395-9a8b-50fcf5a2b907). The offline TypeScript entry
guard checks the caller before queuing the write (e8d686ba-3339-4c49-b741-e492fc61056c).
That inspection alone cannot establish comparative behavior during a
node change. Public writes stay disabled.

The batch failed to identify a unique library executable
(bf3116b0-d5e1-4193-bbf9-b7f711eeb4ef). The warm runner then stopped
at a SQLite count decoding error in the skill review fixture
(a258f9b0-2bde-4eda-a76d-0e53b3a48897). Neither attempt ran staged tests.

Native preflight matched 540 entries (41999fcc-98fc-41d9-aa4e-60f9557507f3).
Contract coverage failed separately on stale inventory and unsupported
claims (47b3708a-458e-4bad-b6ad-e89ca89c5243). Migration remains blocked.
Inventory passed (25ab8bfc-59ba-4f56-9ceb-fccba43c625b). Regeneration,
consistency and review checks passed (13178c97-e642-4c13-bf75-227dbd31b312)
with 753 public mappings, both private exclusions and one open interface.
The matrix remains at 40 of 1,298 green.

The skill review fixture now reads SQLite’s count as `i64` and still
requires zero proposals. The offline warm run (32c09242-92e8-4058-ae0c-075fb3621c89)
passed the skill review and all eleven staged manual tests. Both remote
node settings blocked admission after the lock wait. The local control
passed. Public writes remain disabled and no square gained credit.

### Protect GitHub App callback redirects from caching

Rust now sends `Cache-Control: no-store` on all three tested redirects.
The offline TypeScript replay (9cb2e7e9-2c62-43a6-9593-1c8087c71a97)
returned the same 302 destinations without a cache directive. Both skipped
the exchange for invalid state and missing code and exchanged once for
a valid manifest. Invalid state disclosed no agent identifier.

Strict OpenSpec validation passed (bbe2196e-e005-4f06-a316-392c07099c2e).
The three isolated cases passed (ef7a0639-4133-4e19-9368-05ec6208f9b3).
The five GitHub files and 17 team files matched the frozen batch
`matrix-batch-txaedlyq`. Four GitHub reviews retained their evidence.
The team test again rejected embedded NULs and cancelled replies after
a persona change. The unchanged TypeScript controls saved both replies.

Generation, consistency and review checks passed
(756d0e8e-6c13-4e8d-b16e-44917cf85d2f). The restored team review and new
callback comparison bring the matrix to 41 of 1,298 green. There are 753
public mappings and two private exclusions. The standalone socket event
`tool.approval-required` remains unverified.

Native preflight matched 540 entries (757e2afe-ceba-4ae0-9d04-3d000e7f636d).
Contract coverage failed separately on stale inventory and unsupported claims
(38178568-2204-4246-b324-f6ad8e6312d2). Migration remains blocked.
Public manual writes remain disabled.

### Require fresh consent after cancelling a manual addition

The staged Rust test now retries the same manual after cancellation
during a lock wait. It checks that the new request has a different ID,
rejects the old approval and stays pending until the owner decides again.
All 11 staged tests passed (35551645-4103-459c-b73a-6ab44e09236f).
The offline TypeScript control also required a fresh decision
(03ea1068-ef08-4156-93d1-dc002887e878). This earns no advantage credit.

Native preflight passed (241d28d4-b0c4-4235-9b5c-78d05f093c25).
Inventory still reports one socket event without a directional reference
(d69684a3-a68f-4998-8b89-bc221624c96d). Contract coverage failed separately
on stale source records and invalid parity claims
(d7c4b3e1-d81a-4964-8ac8-81fef1b011eb). Migration remains blocked.

The isolated binary denied public writes even after one-time owner
approval (69f4a597-d1df-4570-99a6-1ba811e2d1d3). Generation, consistency
and review checks passed (4aa8aa30-9b9c-4803-8afd-bb308e627624).
All 1,298 squares remain, with 41 green and no stale reviews. The 753
public mappings and two private exclusions remain separate.

### Stop incomplete approvals in both replay streams

Rust now requires a nonblank tool name and an arguments field alongside
the request ID. Explicit null arguments remain valid. The isolated binary
delivered the valid first row, requested replay without advancing past it
and withheld both the malformed approval and the later token. A different
owner received 404 on both routes (d7cdc0ff-143e-4d6d-bcb6-0982ae7d7e26).

All six review files matched the frozen inputs. The offline TypeScript
projections emitted all three rows for each of seven malformed approvals
on both routes (062614b8-473c-49f5-8b8b-2ea033abcfca). This renews the
events review and adds a trajectory stream advantage.

Native preflight passed (4ac95eda-968c-46b6-9140-cae9ab2997e2).
Inventory passed with one socket mapping open
(da09fd86-51e7-48df-9548-3423284bd062). Separate contract coverage failed
on stale source records and unsupported parity claims
(fca1428e-02ee-4fbc-965f-b4d7426718e8). Migration remains blocked.
Public manual writes remain disabled.

### Reject malformed manual ownership after waiting for the commit lock

The staged Rust check rejected missing, null, blank and numeric owner IDs
for both additions and replacements after one-time approval. The unchanged
owner control remained eligible. The file stayed byte-for-byte unchanged
in every case. All 11 owner consent tests passed
(601100e3-6dba-483a-a696-c93d8b0533f0).

With discovery stubbed offline, the TypeScript handler replaced the target
in all eight cases and retained the unrelated row
(296db1a4-d3c6-4568-916b-5d18559061e2). This comparison covers staged
validation only. Public writes remain disabled and earn no green credit.

Native preflight passed (8d005790-75a0-4ef4-aec2-427ada6e13b4).
Inventory passed with one missing socket mapping
(467f2ce4-63c4-4c39-a7a0-990b5df9921d). Separate contract coverage failed
on stale source records and unsupported parity claims
(33aa6bc4-28c8-41ed-a1f8-34419cc85dc8). Migration remains blocked.

The isolated binary denied public addition after owner approval, with
no discovery connection or file change (61c91851-2cba-4ceb-9a15-3026ffc4a10a).
Matrix regeneration, consistency and review checks passed at 42 of 1,298
green with 753 public mappings and both private exclusions intact
(e6264878-5791-4412-81df-34a498ff5c7c).

### Check browser approval fields before advancing either replay cursor

The isolated binary preserved the original call ID and explicit null
arguments. Both HTTP streams stopped after the valid row and requested
replay for ten malformed browser approvals and seven provider variants.
Neither the invalid row nor the later token escaped. Another owner received
404 on both routes (c7c3a4ee-4c15-4861-ae17-2be7cd1758ca).

The offline TypeScript projections forwarded the malformed browser rows
(11296473-09eb-4423-b362-c43f1b76d484). Both existing reviews matched the
tested snapshot. This extends their evidence without adding credit or
enabling public manual writes.

Native preflight passed (da9fa26b-2ab2-4bc5-ab97-70dcfdbe0c53).
Inventory passed with one missing socket mapping
(6d2c836d-d9b9-481a-b606-3d60fb28b3fb). Separate contract coverage failed
on stale source records and unsupported parity claims
(25fd9126-95b0-4714-8b1e-dd91ce7f4054). Migration remains blocked.

The same frozen source passed all four cases affected by the thread route
change (afd3e460-50c6-45ec-a810-9b87a450b4f4). These cover a late Stop reply,
subscription error headers, webhook identifiers and owner check history.
The retained TypeScript controls matched their manifests
(245fd62f-8c6a-446b-9b3f-08dc09db4bdb). The separate responsibility runner
review kept its original evidence.

Matrix generation, consistency, review and whitespace checks passed
(17cc4057-a057-4f99-b79e-63545787b112). All 42 of 1,298 green squares
remain current. The matrix retains 753 public mappings and both private
exclusions. One socket candidate remains open.

### Prevent caching of owner stream errors

Rust now sends `Cache-Control: no-store` on stream errors. The isolated binary
returned 401 without authentication and 404 for foreign and missing sessions.
The owner's successful stream kept its cache policy and delivered a snapshot
followed by `done` (b7bb35bc-428e-4d60-88cc-666ce565e40e, matrix-batch-mtq1k59v).
The offline Fastify comparison used the TypeScript route prefix with stubbed
authentication and an empty owner lookup. Both 404 responses omitted the
header (040a43dc-ad9d-4354-be65-b31871b0e105,
`.jait/artifacts/gateway-rust/owner-stream-cache-KhtStnym/`).

Strict OpenSpec validation and native preflight passed. Inventory passed
(5510ea21-3f96-48a3-8db5-e87fad0f09fb). Separate contract coverage failed
on stale source records and unsupported parity claims
(aa743384-92b5-4d52-ab62-17589bfc76ff). Both replay reviews matched the
new batch. Matrix generation, consistency and review checks passed
(498d939e-27d1-4077-b461-9ed4090d202b). The stream review raised the count
to 43 of 1,298 green. The 753 public mappings and both private exclusions
remain intact. One socket candidate remains open. Manual writes stay disabled.

### Prevent storage of the last active session

The isolated Rust gateway returned 200 and `Cache-Control: private, no-store`
for both the owner's session and a second account's null result. The offline
TypeScript handler returned the same bodies without a cache directive
(907f2ec6-847b-4322-9703-529e593628cb, last-active-cache-zFbHxSHv).

All 11 isolated binary cases passed with stable inputs
(0c2732fc-6679-43cc-848a-7e0068f2d819, matrix-batch-16ia0qhx). The tested
files matched the 13 affected reviews after checking the route and fixture
changes. Both offline team-room controls reproduced delivery with an embedded
NUL or a previous persona after a startup dependency changed. Neither made a
background fetch (6418f832-23e5-4c20-a782-0cd6ce221d93, team-room-cache-zF6T60Eu).

Strict OpenSpec validation, formatting, native preflight
(c4dd10af-355e-419c-a409-4ee6866eccd8) and inventory
(270790f2-c62b-4d13-9330-09022f5bac68) passed. Separate contract coverage
failed on stale sources and unsupported parity claims
(33ef2109-0ac3-4c26-989b-f42d127f0b27). Manual writes remain disabled.

Generation, consistency and review checks passed with 44 of 1,298 green
(7a853f93-9fe1-44d8-8189-0fcf0cf83b7a). The HTML marks GET /api/sessions/last-active
green. Both private events remain excluded and one socket mapping is open.

### Prevent storage of active session lists

GET /api/sessions/streaming now sends Cache-Control private, no-store after
filtering active sessions by owner. The offline TypeScript handler returned
the expected populated and empty lists without a cache directive. Both
reference hashes matched (streaming-cache-1JSmzG8q,
32da93a5-6a6c-4b8d-844c-656ee1a679fd).

The mapped empty-list test and the two-account active-to-idle test passed.
Six of seven cases passed in 5d323cb5-56e3-4ea4-a805-5bde4e433f02. The
fresh-chat fixture stopped at registration because its second account lacked
an invitation. A separate cancellation regression still timed out after eight
seconds with an empty queue and a failed session
(35cc38f4-0c94-4450-bb68-6e702e3d8224). Neither failure earns credit.

Native preflight passed (ac416b8f-1bbf-4e61-aed3-baf2740b86e6). Inventory
passed with one socket mapping open (ffa433d2-3a35-4ea1-803c-d79fee81b880).
Separate contract coverage failed on stale sources and unsupported claims
(6c80c5a1-ab17-4fbf-bd06-f7d358e655e9). Manual writes remain disabled.

The corrected fixture first verifies that uninvited registration fails,
then accepts an invitation and confirms the other account gets 404 when
searching the fresh chat. All seven offline cases passed
(105f7646-56ef-4fc9-94f6-1dec1bec99d9). After the consent assertions
changed, all three affected cases passed again with unchanged inputs
(1671b8ef-2f12-480b-b5b6-04347bf9a371). This includes the mapped session
test and streaming_lists_are_private_during_and_after_a_turn. Four existing
reviews and the new streaming comparison matched their frozen files.
The review check found no stale inputs (54cf49b9-638b-4447-a642-153478317716).
The separate queued delivery failure remains unresolved.

Matrix generation and check passed (907fa568-c0b3-4cc5-9d0f-e093030731fc).
Streaming privacy brings the total to 45 of 1,298 green. The 753 public
mappings and two private exclusions leave tool.approval-required open.

The timeout diagnostic kept the eight-second deadline and reported only
the failure category. After cancellation the queue emptied, the turn
failed in storage and the provider received no request
(3c5fc9f5-4831-4338-8a3f-4457af6217a1). The category alone cannot
distinguish authority, capacity and append failures.

The independent offline streaming and ownership cases passed with
unchanged inputs (c90eeadf-8ff8-44a0-9e72-fba75a2737a0). All five
review files matched the run. The offline TypeScript control still
showed no Cache-Control for either account. Review, inventory, matrix
generation and check passed (66b7f01f-448f-4ef7-9e41-48dfb862ab8f).
The count stays at 45 of 1,298 with both private exclusions intact.
Native preflight matched all 540 paths. Queue delivery remains open.

### Prevent storage of unread session counts

The Rust handler now sends `Cache-Control: private, no-store` on successful
unread-count responses. The isolated binary returned zero, then one after
new activity, zero for the other account and zero after the owner viewed
the session. The offline Fastify control using the TypeScript handler
returned the expected counts without Cache-Control for either account
(`unread-cache-hNJDUsyT`). The original composed test remains mapped.

All eight offline cases passed with unchanged inputs
(42f7bf7c-7644-4a50-acc4-56c5196c9b19). Nine existing reviews matched
the tested files. The search tie-break regression passed separately for
both indexes (d854d604-46ca-4491-b6fd-7ad4fc82fd1b). Strict OpenSpec
validation passed. Native preflight matched all 540 paths
(ecd5f188-ad9c-42c7-9ac7-b608e0467a50). Separate contract coverage failed
on stale TypeScript inventory (52914194-4a66-44be-b7eb-1801c690134c).
Queued delivery after cancellation and one socket mapping remain open.
Public manual writes remain disabled.

Review fingerprints, regenerated inventory and matrix checks passed
(046057e2-ee16-459a-876a-7b31c176869a). Unread-count privacy brings the
matrix to 46 of 1,298 green. The 755 mapped interfaces include 753 public
mappings and two private exclusions, `chat.shutdown` and
`resource.worker-changed`. Neither receives broadcast credit.

### Diagnose queued requests that fail during storage

The first append of a queued request now classifies local failures with fixed
labels. The public persistence error and transaction guards are unchanged.
Strict OpenSpec validation and the installed formatter passed. Nightly
rustfmt was unavailable.

An offline probe of the dispatch block in TypeScript routes/chat.ts used
a stubbed request and queue store. A throw, 409 and 500 restored the item
in order and cleared the consumed marker. A 200 kept the marker. This
does not establish that a successful response means a durable first event.
See .jait/artifacts/gateway-rust/queued-append-eBGXD6Aw/reference.cjs
and execution f6770370-66ef-4124-a6f5-8435d6776329. No advantage claimed.

Native preflight passed all 540 entries (5115d5de-e1b9-470a-89df-ab1b4975920f).
Separate contract coverage failed on stale TypeScript inventory
(d6c13d4d-c58f-4af2-a60c-42dee2832c6b). Public manual writes stay disabled.

The isolated queue regression failed at its unchanged eight-second deadline
with zero queued items and category unknown. Streaming privacy passed in
the same execution (50debce5-8b25-4c18-88ae-67e97ff725d0). The review
and matrix audit passed at 46/1,298 with 753 public mappings, two private
exclusions and one open interface (36002a42-7072-419d-be43-2b09fade6b6f).
The database worker wraps operation errors. A successful stream response
can precede the request commit, so the status check alone cannot establish
durable delivery. Recovery behavior is unchanged.

With wrapped error handling, the isolated cancellation test still timed out
with category unknown. Streaming privacy passed in the same run
(6bfd0e03-b805-4488-9fa3-749b2d5cf9b3). The isolated library helper rejected
the executable layout before testing (f281e287-a1b6-4d0c-85de-4b9472c19606).
The matrix audit retained 46 of 1,298 green and both private exclusions
(12e50402-ed0f-467a-9273-6c3c350bced1). Native preflight passed all 540
entries (56aa0a9b-ae6d-40dd-8f15-50f70e42c661). Separate contract coverage
still failed on stale inventory (00e49828-a588-4f9d-bc8e-12c0e72d3e28).
The offline TypeScript dispatch control reproduced the four recorded outcomes.
No comparative credit or migration readiness follows from these checks.

### Keep undelivered steering receipts out of transcripts

Both transcript readers now skip a steering.undelivered receipt only when
its sole additional field is a nonblank string queuedMessageId. The owner
can replay the receipt. Extra fields and invalid identifiers still stop
projection. The next queued request reached the provider after cancellation
within the original eight-second deadline. Streaming privacy also passed
in the isolated binary (b0c98607-021a-48ad-a620-dfb21549d7df).
All 1,050 frozen Rust source and test inputs matched the checkout (5cc3144f).
Five library tests passed, including owner replay, malformed receipts and
fixed diagnostics for wrapped errors (c79df885-e050-4ab9-b121-7d05b18be2f0).

The offline TypeScript controller retained an unacknowledged item after
deregistration and cleared a consumed item. The control checks controller
state only (queued-append-eBGXD6Aw/steering-reference.log, hashes 5cc3144f).
It cannot establish end-to-end delivery or loss. No new credit.

Review and inventory checks passed (55e1df8a). Regeneration and audit
(f945a8a0) retained 46 of 1,298 green, 753 public mappings and two private
exclusions. The approval socket candidate remains open. Native preflight
passed 540 entries. Separate contract coverage failed on stale TypeScript
inventory (992462c3). Manual writes remain disabled.

### Isolate supervised approvals

The owner received a correlated chat approval and consent event. The
foreign socket stayed isolated. The approval and session regressions
passed (acb1665a-f211-4187-ae67-f9a6b7e65f56). All 1,050 Rust inputs
matched the checkout (c8a1d487). The isolated TypeScript control translated
the request for chat and declined it for a saved agent. Neither establishes
a standalone approval broadcast. Leave that mapping open.

Strict validation passed (fbf88016). The reference hashes, refreshed
stream review and regenerated matrix passed verification (12cd74e7).
46 of 1,298 remain green with 753 public mappings and two private
exclusions. Native preflight passed 540 entries (6ffb1b9b). Separate
contract coverage failed on stale inventory and invalid claims (7a148469).
Manual writes remain disabled.

### Protect pending consent lists from caching

Rust sends `Cache-Control: private, no-store` on successful pending lists.
Only the owner saw the pending ID and both accounts saw empty lists after
approval. The extracted TypeScript handler with fixture authorization
returned the expected lists without this header (2b9f2cee).

Strict validation passed (80424953). Four isolated binary cases passed
(4a11a27e-552e-43cc-bb0b-ae75f1a6266d). The reference and 1,050 Rust
inputs matched (9cec0a6d). Focused formatting passed (01e6c9fa). Whole-file
formatting flagged an unrelated existing difference in binary_thread_turns.rs.
The review, inventory and matrix checks passed (f5f771f1). Pending lists
bring the total to 47 of 1,298 green. The 753 public mappings and two
private exclusions leave one socket candidate open.

Native preflight passed all 540 entries (0d7c3db4). Separate contract
coverage failed on stale inventory and invalid parity claims (fe76d834).
Manual writes remain disabled.

### Preserve the approved manual operation during a lock wait

The staged Rust regression now checks that an identical insertion,
deletion or duplicate under the same owner invalidates one-time approval.
Unchanged creates and updates stay eligible. The stored bytes stay intact.
The offline TypeScript handler accepted all four cache and disk fixtures
and saved a single target (167ab8f7). This comparison covers the handler
with a stub manager, not a live concurrent write.

Strict OpenSpec validation passed (1862394f), as did 13 warm library
tests (2491eace). The first binary run timed out on the build lock
(465c083b). The isolated retry passed (9485e9a6) with writes still
disabled after owner consent. All 1,050 frozen source and test files
matched (6fdd3121). The checkout also contained an unrelated Obscura
JavaScript file absent from the snapshot.

Native preflight passed all 540 entries (ec6d0cb6). Separate contract
coverage failed on stale inventory and invalid claims (9a914771).
The review, inventory and matrix audit (bd13e6a1) retained 753 public
mappings and two private exclusions with one socket mapping open.
Staged validation earns no public credit. 47 of 1,298 remain green.

### Protect consent counts from caching

Rust sends `private, no-store` on successful count responses. The owner
saw one request and the second account saw none. Both saw zero after
resolution. The offline TypeScript count handler returned the same counts
without a cache directive (count-cache-fNBxSUOB/reference.log).

Strict OpenSpec validation passed (e5beb144). Five isolated binary cases
passed in 554e41bd. The batch failed because the unqualified shutdown
selector ran zero tests. The qualified shutdown test passed in c9b96e08
with matching manifest, image, gateway and test binary hashes. Inventory
verification (136589c4) retained the existing mappings and added the
two-account count test.

Native preflight passed all 540 entries. Separate contract coverage
failed on stale inventory and invalid claims (6355a1db). The review and
regenerated matrix checks passed (97be1e30) with 48 of 1,298 green,
753 public mappings and two private exclusions. The standalone
`tool.approval-required` socket mapping remains open. Manual writes
remain disabled.

### Keep saved tool approval lists out of caches

Rust sends `private, no-store` on successful GETs of saved tool approvals.
The second account saw no approvals and could not clear the owner's two.
The offline TypeScript handler returned two and zero with no cache header
using a stub approval store (b1bdfe46, approval-list-y06lm5SL). Strict
OpenSpec validation passed in the same execution.

Five isolated cases passed (a3bdc061), including pending list and count
privacy, both private-event exclusions and disabled manual writes after
one-time consent. All 1,050 frozen source and test files matched
(3d1ef768). Inventory passed (839d90da). Native preflight passed all
540 entries (fcc7fd57). Separate contract coverage failed on stale
inventory and invalid claims (a09fe2d3).

The review and regenerated matrix checks passed (52767ef1). There are
49 of 1,298 green squares, 753 public mappings and two private exclusions.
The standalone tool.approval-required socket mapping remains open.

### Keep the active consent policy out of caches

GET /api/consent/policy now sends Cache-Control: private, no-store on
success. The offline TypeScript handler returned both permission sets
without the header (46a66176, stub authentication, strict OpenSpec passed).
The Rust binary rejected anonymous reads without policy fields. Both
accounts saw the same policy with matching counts and mandatory consent
for unknown tools.

All five offline cases passed (005cd4b2), including both private-event
exclusions and disabled manual writes after one-time consent. All 1,050
frozen source and test files matched. Git ignores the additional local
preview script obscura_click_guard.js. Inventory passed (399bef07) and
native preflight passed all 540 entries (fc3bb908). Separate contract
coverage still failed on stale inventory or invalid claims (59a97cf9).

Rechecked pending lists, counts and saved approvals against the same
build. Reviews and the regenerated matrix passed at 50 of 1,298 green,
753 public mappings and two private exclusions. The standalone
tool.approval-required socket mapping remains open.

### Keep individual consent requests out of caches

GET /api/consent/:id now sends Cache-Control: private, no-store on
successful owner reads. The offline TypeScript handler returned the
pending request without that header (50fd6c1b). The comparison used
stub authentication and session ownership with the reference pending
status check. Strict OpenSpec validation passed.

The owner saw the correct request and session before approval. The Rust
binary rejected anonymous access and hid the request from another user
and from the owner after approval. All five offline cases passed
(44a7679d), including both private exclusions and disabled manual writes
after one-time consent. All 1,050 frozen source and test files matched.
The initial inventory passed (cf514e77). Native preflight passed all
540 entries. Separate contract coverage failed on stale inventory or
invalid claims (97fd87d9).

Inventory recheck cb9b605d added only the individual request test.
The shared fixture also passed three stream cases (ba190bce). Rust
kept foreign and missing stream responses out of caches. The unchanged
TypeScript reference omitted Cache-Control on both denials.

### Keep session approval status out of caches

Rust sends Cache-Control: private, no-store on successful owner reads
of GET /api/consent/pending/:sessionId/approve-all. The offline TypeScript
handler with stubbed credentials and session storage omitted the header
before approval, while enabled and after revocation (25379d8a). Rust
returned the correct session and flag each time. Anonymous and foreign
requests received 401 and 404 respectively without the flag.

Strict OpenSpec validation passed (e9953c93). Five offline tests passed
(8ba36948), including both private exclusions and disabled manual writes
after one-time approval. All 1,050 frozen source and test files matched.
Inventory passed (6f107d18) and native preflight passed all 540 entries.
Stale inventory or invalid claims still block contract coverage (7e1ef554).
The reviewed matrix passed at 52 of 1,298 green with 753 public mappings
and two private exclusions. One socket mapping remains open.

### Keep session pending requests out of caches

Rust sends Cache-Control: private, no-store on successful owner reads
of GET /api/consent/pending/:sessionId. The binary returned the pending
request before approval and an empty list afterward. Anonymous and
foreign callers received 401 and 404 without the request. The offline
TypeScript handler omitted Cache-Control on both owner responses with
worker mirroring disabled (e5a2162b).

Strict OpenSpec validation passed (9ed4b2bf). All eight offline cases
passed (e096af95), including three stream regressions, both private
exclusions and disabled manual writes after one-time consent. All
1,050 frozen source and test files matched. The checkout also contained
a preview script outside that snapshot. Inventory retained the original
session test and accepted the additional mapping (03c55452). Native
preflight passed all 540 entries (14ea19ff). Stale inventory or invalid
claims still block contract coverage (310df599). The review audit found
no stale records (4af795b3).


### Keep trust lists out of caches

Rust sets Cache-Control: private, no-store on successful authenticated
GET /api/trust/levels responses. The offline TypeScript route returned
empty and populated lists without setting Cache-Control. The Rust fixture
checks both authenticated accounts after a reset and rejects anonymous
reads without disclosing the fixture.

Both OpenSpec changes passed strict validation. The temporary chat
build fixes retained the search arguments and decoded SQLite counts as
signed integers. The restart test passed (e27d6dca). Native preflight
passed all 540 entries (c31f8ac0). Stale inventory or invalid claims
still block contract coverage (8ceaef9b). A new question-fork test
changed the shared fixture during verification (66db4405). That run
received no credit.

Inventory passed (2ca4a1cf). Strict mapping reached 755 of 756
(33e966e4). The standalone tool.approval-required socket event still
lacks evidence. Both private exclusions rejected all six invalid
claims (daffd432). The interrupted run d566d8c3 supplied no evidence.

The next batch passed 14 cases but returned 503 on an explicit
question fork (35344b51). The fixture cleared TMPDIR in a read-only
container. The child now uses the existing disposable root outside
the simulated project. Strict OpenSpec validation passed for this
fixture change. All prior assertions and isolation settings remain.

All 15 offline cases passed (4aef9f6d), including the explicit fork
and the check that owner approval leaves manual writes disabled.
All 18 affected reviews matched the tested Rust files. The checkout
also had an extra preview script with no Rust reference found.
Inventory retained every prior entry and both private exclusions
(b72b99e5). POST /api/email/draft adds a second open mapping.

### Verify draft review isolation

The offline email binary rejected anonymous draft review without
returning mailbox details. A foreign account and a missing account
returned identical 404 errors. An owner request without a draft ID
returned 400 before provider access (ab806789). Strict OpenSpec
validation passed (dcd22c81). Inventory changed only the draft
mapping (ab16159c). The web client references POST /api/email/draft
but the TypeScript gateway has no matching handler in the inventory.
This regression earns no comparative credit.

Native preflight passed all 540 entries (e88788fd). Contract coverage
failed on 27 changed references and two missing persona agent test
identifiers (1493c593). The standalone tool.approval-required socket
mapping remains open. Both private events remain excluded.

### Keep individual trust levels out of caches

Rust now returns Cache-Control: private, no-store on successful
GET /api/trust/levels/:actionType responses. The offline TypeScript
handler returned states with zero and three approvals without setting
a cache header (0221e86f). The Rust binary checked the header before
and after a reset with two authenticated accounts. An anonymous read
returned 401 without action data or counts.

Strict OpenSpec validation passed (f7ce82f2). All five isolated cases
passed (8d65931d), including both private exclusions and disabled
manual writes after one-time consent. The frozen Rust inputs matched
all three affected reviews. Direct inventory verification passed
(da236aa9) after an inconclusive wrapper result. Native preflight
passed all 540 entries (2d457e4b). Contract coverage remains blocked
by 27 changed references and two missing persona agent case IDs
(3ac25b91). The standalone approval socket mapping remains open.

### Keep secret metadata out of caches

Rust now sends Cache-Control: private, no-store on successful GET /api/secrets
responses. The offline TypeScript handler omitted it for empty, populated,
type-filtered and other-account lists (32506c11). The Rust binary checked
all four cases, rejected anonymous access and kept secret values out of
the responses. Both private events stayed off the socket and one-time
owner approval still left manual writes disabled (fc32b77f).

Direct inventory verification passed (8e6b0466) after the first wrapper
failed without a diagnostic. Native preflight passed all 540 entries
(4e222aa0). Contract coverage failed on 27 changed references and two
missing persona agent case IDs (9871d52a). The standalone approval
socket mapping remains open.

### Keep pending secret requests out of caches

Rust sends Cache-Control: private, no-store on successful GET /api/secrets/requests
responses. A terminal password prompt appeared in the owner's session-filtered
list and another account saw an empty list. The offline TypeScript handler
omitted Cache-Control in both cases (ed8e0722). All seven offline cases passed,
including both private event exclusions and the manual write block after
one-time approval (a1bfc50a).

Inventory verification passed (91a130d2). The standalone approval socket
mapping remains open. Native preflight passed all 540 entries (a4c3df63).
Contract coverage still failed on 27 changed references and two missing
persona agent case IDs (af18ad1f).

### Preserve disabled UTCP manuals during replacement

Rust rejects disabled or malformed enabled flags before requesting consent
and checks the stored target again under the commit lock. Explicit true
and omitted flags remain eligible for private staging. The offline TypeScript
handler with in-memory storage and stubbed discovery re-enabled both a
disabled manual and one disabled at lock acquisition (f3bd51e5).

The isolated unit helper expected debug/deps but nightly Cargo used
debug/build (ead0239a, f66565f8). All 13 staging tests passed in the
documented exclusive Cargo mode (458a408a). Three isolated offline binary
cases passed (6be03e2c), preserving both private exclusions and denying
manual writes even after one-time approval. No public credit was added.

Inventory passed (c4793bcb). Native preflight passed all 540 entries
(0c6ae47a). Contract coverage failed on 27 changed references and two
missing persona agent case IDs (73811b09). Matrix regeneration and
verification preserved 57 of 1,299 green squares and 756 of 757 mappings
(acfbfd17). The standalone tool.approval-required mapping remains open.

### Keep authenticated session lists out of caches

Rust sends `Cache-Control: private, no-store` on successful session lists.
The isolated binary verified the owner's list, a one-item page with more
results and a second account's empty list. The extracted TypeScript handler
omitted the header for both accounts with and without a limit (f3a004cb).

All nine offline cases passed against unchanged inputs (4a0d25d2), including
both private event exclusions and the manual write block after consent.
The run also refreshed the tests behind nine existing reviews.

Inventory passed (363d9bce). Native preflight passed all 540 entries
(4c9df967). Contract coverage failed on 27 changed references and two
missing persona agent case IDs (10f9906e). The standalone approval socket
mapping remains open.

### Keep assistant profile details and misses out of caches

Rust sends `Cache-Control: private, no-store` when the owner reads a saved
assistant profile after restart. A foreign read and an owner read after
deletion return the same protected 404 response. The extracted TypeScript
handler omitted the directive in all three offline cases (36aec2f7).

Four isolated binary cases passed (e9074f7f), including both private event
exclusions and the manual write block after consent. Inventory passed
(baec1be1) with the standalone approval socket mapping still open. Native
preflight passed all 540 entries (02ec83d3). Contract coverage failed on
27 changed references and two missing persona case IDs (a04971d2).

### Keep assistant profile lists out of caches

Rust sends `Cache-Control: private, no-store` on successful assistant profile
lists. The regression checks an owner's saved system prompt after restart
and another account's empty list. The extracted TypeScript handler omitted
the header in both offline cases (68559b57).

Six isolated binary cases passed (5eb8e331), including both private event
exclusions, the manual write block after consent and the two service cases
affected by a shared helper change. Inventory passed (bbc197c1) after adding
the download fixture reference. The approval socket mapping remains open.
Native preflight passed all 540 entries (7d472ec1). Contract coverage failed
on 27 changed references and two missing persona case IDs (d683e65a).

### Reject unsupported agent profile actions before storage

The Rust management handler now accepts only the five documented actions.
An invalid action could previously enter the update path with a saved ID and
valid profile fields. In direct offline calls, the extracted TypeScript
handler reached the mock save method for all six invalid inputs and the
valid update control. Unauthenticated calls never touched storage (1e7fd1be).
This comparison covers direct calls only. It does not establish that the
registry accepts invalid actions or justify new public interface credit.

Both Rust tests passed. Invalid actions made no storage calls and supported
actions retained owner scope. Four isolated binary cases passed with unchanged
inputs (7618426b), covering profile validation and cleanup, both private event
exclusions and the disabled manual write path after consent. Inventory passed
(b2787d65). The standalone approval socket mapping remains open.
Native preflight passed all 540 entries (cf17ceea). Contract coverage failed
on 27 changed references and two missing persona test IDs (90bacd00).

### Keep message context snapshots out of caches

Rust now applies the private history response helper to successful context
reads, including null snapshots. The offline TypeScript handler with stubbed
database rows omitted Cache-Control in both cases and returned 404 for another
account (7c98d2b7). The transcript page itself already had cache protection.
Inventory passed (4fb8e481). Native preflight passed all 540 entries (f8a576c9).
Contract coverage failed on 27 changed references and two missing persona
test IDs (bab5d54d). The standalone approval socket mapping remains open.

Six isolated binary cases passed with unchanged inputs (8a6374ad). They
covered message context, transcripts, session ownership, both private event
exclusions and the disabled manual write path after consent. The session
ownership case also refreshed the four reviews sharing the changed route.

### Keep stored sub-agent output out of caches

Rust now returns Cache-Control: private, no-store with a successful sub-agent
read. The extracted TypeScript handler returned stored output without that
header in an offline comparison with stubbed storage. A missing row and a
different account both received 404 (486b2e47). The Rust change leaves the
session owner check and the two database lookup keys intact.

Inventory passed (e4524a68). The standalone approval socket mapping remains
open. Native preflight passed all 540 entries (506b7367). Contract coverage
failed on 27 changed references and two missing persona test IDs (1a57f38b).

Six isolated binary cases passed with unchanged inputs (dc065efb). They
verified the stored body and cache header, session ownership, transcript
and context reads, both private event exclusions and the disabled manual
write path after consent. Five existing reviews shared the tested files.

### Keep shared session streams out of caches

Rust adds private and no-store to the existing no-cache and no-transform
directives for successful shared streams. The offline TypeScript header
writer returned only no-cache and no-transform for an authorized member.
The denied request returned 404 before opening the stream (1e41dfb4).

Inventory passed with 754 mappings (2fc27210). One socket mapping remains
open. Native preflight passed all 540 entries (3cfeb291). Contract coverage
failed on 27 stale references and two missing persona test IDs (e23fbb20).

Six isolated binary cases passed with unchanged inputs (36d64a05). They
verified the filtered snapshot, cache directives, revocation and reconnect
denial, owner access, both private event exclusions and the disabled manual
write path after consent. Six existing reviews shared the tested files.

### Keep pending session plans out of caches

Rust sends private, no-store on successful plan reads. The offline
TypeScript handler returned action arguments without Cache-Control.
It denied another account before reading the plan and returned 404
for an absent plan (f1ead294). The comparison covers caching only.

Inventory passed with 754 public mappings (d551f137). One socket mapping
remains open. Native preflight passed all 540 entries (18e46659). Contract
coverage failed on 27 stale references and two missing persona test IDs
(af195e9b).

Eight isolated binary cases passed with unchanged inputs (262a54f7).
They covered the owner response and cache policy, denial for another
account, plan actions, both private event exclusions and the disabled
manual write path after consent. Nine prior reviews shared tested files.

### Keep stored runtime snapshots out of caches

Rust sends private, no-store after the stored session owner check.
The offline TypeScript handler returned idle and queued states without
Cache-Control. It denied another account before reading the snapshot
(d54b9ca9). The comparison covers caching only.

Inventory passed with 754 public mappings (222c4ba6). One socket mapping
remains open. Native preflight passed all 540 entries (eeda5f80). Contract
coverage failed on 27 stale references and two missing persona test IDs
(d24de9e7).

Two runs rejected changes in the shared plan fixture. Nine isolated
cases then passed with unchanged inputs (23372888), including the
meeting filter, both private exclusions and disabled manual writes after
consent. Eleven existing reviews shared the tested files. The interface
tests still fail at 756 of 757 (027a53ed). The chat stream converts
tool.approval-required to approval_required. This does not establish
delivery of a standalone socket event.

### Keep session goals and history out of caches

Rust sends private, no-store on successful owner reads of the session loop.
The offline TypeScript handler returned empty and populated histories
without Cache-Control. It denied another account before reading either
record (ac0b254d). The comparison covers caching only.

Inventory passed with 754 public mappings (c8a6a75a). The interface
check remains blocked by one open socket mapping (027a53ed).
Native preflight passed all 540 entries (cbfeb028). Contract coverage
failed on 27 stale source references and two invalid persona test
claims (e248e586).

Twelve isolated cases passed with unchanged inputs (caa0aab9).
They covered session ownership, loop reads and actions, both private
event exclusions and disabled manual writes after consent. Fifteen
existing reviews shared the tested files and retained their claims.

### Keep recorded session changes out of caches

Rust sends private, no-store when an owner reads a recorded change.
The offline TypeScript handler returned the change without Cache-Control.
It denied another account before accessing the audit record and returned
404 for a missing change (49e003dc). The comparison covers caching only.

Native preflight passed all 540 entries (838d7735).
Inventory passed with 754 public mappings (a5a683f2). The standalone
tool.approval-required socket event remains open. Contract coverage
failed on 27 stale source references and two missing persona test IDs
(063af612).

The first run rejected a concurrent browser-profile fixture change
(e4f310b6). Ten isolated cases then passed with unchanged inputs
(f2b61a5d), including browser-profile isolation and parser errors. They
verified the owner response, missing authentication, other-account
denial, malformed records, both private event exclusions and disabled
manual writes after consent. Ten existing reviews shared the route file.
The browser-profile review also matched the new snapshot.

### Keep individual job runs out of caches

Rust sends private, no-store when an owner reads an individual job run.
The offline TypeScript handler returned job output without Cache-Control.
It denied another account before reading the run and returned 404 for
missing jobs and runs (da30b285). The comparison covers caching only.

Native preflight passed all 540 entries (54b8cf74). Inventory passed
with 754 public mappings (1eab3957). The standalone tool.approval-required
socket event remains open. Contract coverage failed on 27 stale source
references and two missing persona test IDs (91508ff6).

Four isolated binary cases passed with unchanged inputs (a25b53b8).
They checked the owner response, missing authentication, other accounts,
missing records, both private event exclusions and disabled manual writes
after consent. The recorded session change review used the same test and
matched the tested snapshot.

### Keep job history pages out of caches

Rust now sends `Cache-Control: private, no-store` on successful
`GET /api/jobs/:id/runs` responses. The offline TypeScript handler
returned two populated pages and an empty third page without that header.
It denied another account with a 404 before reading any runs (89fead99).
The comparison covers cache policy only.

Native preflight passed all 540 entries (adb146a7). Inventory passed with
754 public mappings and one open socket mapping (17365ab5). Contract
coverage remains blocked by 27 stale references and two missing persona
test IDs (06aca20b).

Six isolated cases passed with unchanged inputs (4adee357). They checked
owner access, other-account denial, distinct runs across pages after
restart, the empty page, individual run details, both private event
exclusions and disabled manual writes after consent. The individual
run review matched the new shared response helper.

### Keep scheduled job details out of caches

Rust sends `Cache-Control: private, no-store` on successful reads of
`GET /api/jobs/:id`. The offline TypeScript handler returned the owner's
prompt and execution review without a cache directive. It returned 404
for another account before reading the review (ef47b83f). The advantage
covers caching only.

Native preflight passed all 540 entries (575c25f2). Inventory passed with
754 public mappings (b519a813). The approval event still lacks a socket
mapping. Contract coverage failed on 27 stale references and two missing
persona test IDs (4ca88b61).

Six isolated cases passed with unchanged inputs (47b81dfc). The job
fixture checked the owner response header, ID and name and denied another
account. Both run reviews matched the tested files. The private events
stayed off the socket and manual writes remained disabled after consent.

### Keep scheduled job lists out of caches

Rust sends `Cache-Control: private, no-store` on successful `GET /api/jobs`
pages. The offline TypeScript handler returned a prompt and execution
review on the owner's page. It omitted Cache-Control on that page, the
filtered empty page and the other account's empty page (10d197c8).
The comparison covers caching only.

Native preflight passed all 540 entries (a2125aba). Inventory passed with
754 public mappings and one open socket mapping (5af20be1). Contract
coverage failed on 27 stale source references and two missing persona
case IDs (b69d16d2, 5512e7f8).

Six isolated cases passed with unchanged inputs (eaf7743a). The list
test checked the header, status, totals and items on all three pages,
including the job ID on the owner's page. The three related reviews
matched the tested files. Both private events stayed off the socket and
manual writes remained disabled after consent.

### Keep job provider models out of caches

Rust sends `Cache-Control: private, no-store` on successful reads of
`GET /api/jobs/providers/available`. The offline TypeScript handler
returned the owner's model and an empty provider map for another
account, both without a cache directive (ac3fe7b5). The comparison
covers caching only.

Native preflight passed all 540 entries (6ad440ec). Inventory passed
with 754 public mappings (d09891c2). One socket mapping remains open.
Contract coverage failed on 27 stale references and two missing persona
test IDs (b5817253).

Six isolated cases passed with unchanged inputs (6977d7c0). The provider
test checked the cache directive and missing credentials while retaining
the local model and timeout checks. Four related reviews matched the
tested files. Both private events stayed off the socket and manual
writes remained disabled after consent.

A separate tool mount change required a fresh Floorplan check. With
a blank project root, TypeScript returned "A project is required"
(f134580c). The Rust status request matched the authorized session
folder response (98e6b78a). The existing comparison retains its scope.

### Retain the internal approval comparison

The approval callback stays in its historical position on the map.
It receives no public socket credit. All 1,299 prior labels remain in
order alongside five new sources. The public table still contains
754 mappings and two private exclusions (4f118e48). All 39 targeted
regressions passed (01368953), as did matrix generation and verification
(207a7baa). The rendered detail identifies the provider callback (8c5f0ae5).

The review check failed on 30 comparisons with changed files (1a633715).
Only 42 of 1,304 squares retained credit. Native preflight passed all
545 entries (ba3a22af), inventory passed (cc2e4074), and contract
inventory validation passed separately (c0d20724). Full parity still
has 3,786 pending requirements.

### Check repeated owner fields after approval

The offline TypeScript loader kept the last owner in both field orders
(ee9b5f3c). When the approved owner came last under an escaped spelling
of the same key, the loaded record looked unchanged.

The Rust regression introduces that conflict while a one-time approval
waits for the document lock. It checks rejection, lock release and exact
file contents. The existing single-owner case checks that an unchanged
record still qualifies. All 15 baseline checks passed (b32bbab4).
All 16 checks passed with the new regression (f74b7bcd). The five
reviewed Rust files matched their recorded hashes before and after the
run. The isolated binary check is pending. Manual writes remain disabled. This test change earns no additional matrix credit.

### Isolate managed preview dependencies and six loopback cases

The offline runner now selects six additional integration cases by exact
name. Only the managed preview test gets the checked Python runtime and
a short private socket directory. The control in the same suite kept
its original command. The unchanged helper accepted its expected request
and rejected port publication. Changes to the helper, interpreter or
module set prevented execution. All 29 runner checks passed (974349a1).

The seven selected test files and helper matched the frozen copy
(4e7d477e). Their binary results are pending. Matrix regeneration and
verification retained 754 public mappings and both private exclusions.
The review check failed and 48 of 1,304 squares retained credit (2f7fd08b).

All 12 prompt contract checks passed (8842a8f3). The default identity
text differs from the previously reviewed source. Native preflight still
flags that reference (7b575de7). The historical fingerprint is unchanged.

### Review the default prompt identity against the serial contract

The only change from the reviewed registry was DEFAULT_IDENTITY. The
embedded Rust constant matched the export and asset extraction passed.
Changing any one of the five recorded inputs rejected the review (0434e6e9).
All 12 serial contract tests passed (8842a8f3, contract-runs/run-1gvjBc).
The ledger retains the earlier fingerprint, receipt and review. Its targets
and verification status are unchanged (ff4ac86e).

Native preflight passed all 545 entries (19dffafa). The separate contract
audit passed inventory validation with 3,786 parity requirements pending
(98d0fd85). Inventory and matrix generation and verification kept 754 public
mappings and both private exclusions (ea1e2c1b). The matrix now reports
47 of 1,304 green. Review validation still fails with 25 stale comparisons
(d29f6d3d), including changes in thread recovery and team messaging.
This registry review grants no matrix advantage.

### Recheck the disabled manual write after one-time approval

All three UTCP cases passed individually in the isolated 27-case run
(5b92c76b, matrix-batch-owu81v6p). The owner approved the request once.
The public call still returned an unknown-tool result, cleared its pending
request, left the manual bytes and listing unchanged and made no discovery
connection. Repeated owner rejection and canonical approval also passed.
The runner confirmed the three logs and strict OpenSpec passed (08316560).
The five reviewed Rust inputs and approval fixture match the live files
and both snapshots (3e38d1f0).

The batch failed its final check because thread recovery and team delivery
changed during execution. Full verification remains pending. The next
snapshot covers 35 cases. Ten more cases resolved after authentication
and route edits (b2934763). The offline TypeScript Stop replay cleared a
newer recovery record (62ec091c). The Rust stop binding and logic after
authentication still match the snapshot, but the authentication path changed.

Inventory, regeneration and the matrix check retained 754 public mappings
and two private exclusions (439d5b3b). Review validation failed with 55
stale comparisons, leaving 17 of 1,304 green. No new credit was awarded.

### Recheck private team replies against the current reference

Both offline replays used the nine TypeScript inputs in the matrix review.
The older fixture manifests predate changes to team-chat.ts and threads.ts.
The reference stored a reply containing a NUL and delivered a reply after
the saved persona changed. Neither replay attempted a background fetch
(b15c7415). The isolated server import required safe-update.mjs read-only.

Rust rejects a NUL before writing activity. It checks the assignment while
waiting and again inside the immediate transaction. All eight reviewed
Rust files matched the frozen copy and the batch selected
`unbound_team_delivery_validates_private_replies_through_the_binary`
(0eb337a0). The comparison hashes are in team464/comparison.sha256 under
the gateway-rust artifacts. Binary verification remains pending. No new
credit was assigned.

### Match the duplicate login replay to the Rust requests

The offline reference accepted all three raw request bodies extracted
from binary_auth.rs, including a null first password and an escaped
duplicate key. It rejected the wrong password and accepted a single
valid pair. No background fetches occurred (277ab23a). The replay and
input hashes are under gateway-rust/login465 in the project artifacts.

The current login parser checks the original JSON before password work.
The binary regression requires a bad-request response without a cookie
or token. It is absent from the active snapshot selection and needs a
fresh isolated run against the changed auth.rs. No review was renewed.

### Recheck Floorplan saves, refreshes and build times

The isolated reference replay (986ab593) reproduced the earlier results
for two save scenarios, three refresh scenarios and eight timestamp cases.
Both concurrent saves succeeded but only billing persisted. A scan changed
the active build’s input from generation one to two. For copied HTML the
gateway reported the copy time while the bundled status script reported
the graph build time. The replay and hashes are in gateway-rust/floor466
under the project artifacts.

Only routes/auth.rs differed from the three Rust reviews. The running
batch selected the session-root case alone for Floorplan. These three
comparisons still require fresh binary evidence. No credit was added.

### Check request limits after the shared authentication change

The 35-case run (16c91595) stopped during compilation after waiting
1,021 seconds for the queue. It produced no verified report. The next
offline run (5111504e) includes the ten previously missing cases.

All nine request limits in routes/meeting_recordings.rs match HEAD.
Seven handlers extract MeetingOwner before ParsedBody. The question
handler still checks configuration before reading the body. Submit and
retry both extract the owner before calling their shared parser. This
source comparison alone earns no credit.

Native preflight passed 545 entries. The separate contract inventory
check (1e8b7c18) passed with 3,786 requirements still pending. Logs are
under gateway-rust/offline467 in the project artifacts.

### Protect vault mappings during a plain UTCP replacement

A plain proposal supplies an empty vaultVariables object. The staged
validator now requires the matching saved manual to have an empty object
before consent and again under the commit lock. A populated, absent or
malformed mapping blocks replacement. Other manuals keep their mappings.

The isolated TypeScript replay preserved a synthetic binding on denial
but erased it after one-time approval. Discovery was stubbed and no fetch
occurred. The replay, hashes and logs are under gateway-rust/vault468
in the project artifacts. Native preflight passed 545 entries (b2d1a876).
Contract inventory passed separately (2925fd1f), with 3,786 requirements
pending. The staged regression (4a99ce5f) and public binary batch
(5111504e) still need verified results. The binary snapshot predates this
guard. Manual writes remain disabled and no credit was added.

### Check approval replay after reconnecting

The offline TypeScript projections emitted the malformed approval and
later token in all 68 cases (5a002b80). Both routes advanced to event 3
whether replay started at the beginning or after the valid first event.
The fixture covers 17 malformed approvals per route and starting point.
No fetch occurred. The inputs and output are under gateway-rust/events469
in the project artifacts.

The frozen Rust source predates the shared batch publisher change in
runtime/chat_events.rs. Both stream reviews still need a fresh run of
session_sub_routes_are_owned_through_the_binary. No credit was added.

### Check a vault mapping added immediately after the consent decision

The offline TypeScript fixture loaded two valid manuals. It added a
synthetic mapping to the target after consent resolved and before the
executor resumed. One-time approval erased the new mapping. Denial kept
it. Both preserved the other owner's manual. Discovery was stubbed and
no fetch occurred (26b3ccc0, gateway-rust/late472/valid.log). The first
fixture used an invalid template name for the control and was discarded.

Rust's staged validator rereads the target under the document lock.
The regression changes the file while admission is blocked, then checks
the saved bytes and lock release. The filtered build (4a99ce5f) failed
executable validation before testing. The warm Cargo run (59fb059b)
retains both filters and the batch result checks. The earlier binary
batch (5111504e) failed its source freshness check. Neither failure
supports credit. Public manual writes remain disabled.

### Reproduce a gateway reset during provider refresh

Eight cold TypeScript reads shared one availability probe. At exactly
60 seconds a stale read started a refresh. After the registry changed
and the cache was invalidated, both a normal and a forced read joined
the superseded refresh. The next cached read also returned the old row.
A later forced read recovered the replacement. The isolated fixture
used a controlled clock and no network (4596c861, gateway-rust/cache473).

The provider helper contract requires ordinary invalidation to share
work. The proposed change applies only to explicit gateway resets.
Strict OpenSpec validation passed (64edd1e3). The Rust regression is
prepared outside the active builds and has not run. The matrix check
retained 754 public mappings and both private exclusions (f9b91038).
The review gate failed with 57 stale reviews. No credit was added.

### Discard provider probes superseded by a gateway reset

A model reset now clears the availability cache and flags the active
round for replacement. The worker finishes that round, discards its
rows and queries the registry again before replying to shared readers.
The protected ordinary invalidation behavior and account filters stay
in place. Repeated resets can extend the wait for new rows.

The warm regression (ec53d84e) blocked the refresh at the 60-second
boundary. Two resets caused one replacement round. Normal, forced and
cached reads saw the replacement, where the offline TypeScript fixture
(4596c861) returned old rows. Native preflight passed for 545 sources
(929389dd). Contract inventory validation passed with 3,786 requirements
still pending (d820cac8). Binary verification remains open.

The separate UTCP batch passed all 16 selected tests with the staged
source hash unchanged (59fb059b), including malformed and late vault
bindings, cancellation and ownership checks after lock admission.
Manual writes remain disabled. All 46 earlier binary cases passed
individually, including browser startup, but chat source drift failed
the final check (24d8baac). No green credit was added.

#### Reassigning a provider ID during the first authentication check

The isolated TypeScript cache and registry replay (27f0779a,
`.jait/artifacts/gateway-rust/picker475`) held a synthetic auth check
open, reassigned its ID, invalidated the cache and requested a forced
refresh. Filtering by current visibility let the second owner see the
first synthetic username on the original, forced and cached reads.
A later forced refresh returned the second username. Removal hid the
row and an unrelated user saw nothing throughout. The fixture stubbed
unrelated module exports and exercised the visibility predicate only.
It does not establish that the HTTP route permits ID reassignment.

Rust checks adapter identity after probing. A matching Rust race
regression is still needed. The picker unit double also returns auth
immediately, unlike cold ACP adapters. No comparison credit added.
Matrix regeneration and checking retained 754 public mappings and two
private exclusions. Review validation failed with 57 stale reviews and
15 of 1,304 squares green (cfb26d9a).

#### Provider replacement while paired discovery is pending

The isolated replay in `.jait/artifacts/gateway-rust/listing476`
(ef87a38d) held paired discovery after the gateway rows had been
filtered. The TypeScript registry and cache supplied the original
authentication result in all four cases. A second visibility check by
ID excluded removal and transfer but still accepted the old result
after replacement by the same owner. A forced read then saw the new
result. This models the route’s ordering with synthetic adapters and
stubbed unrelated exports. It does not exercise a live HTTP route.

The Rust route already filters by ID after reading accounts, but the
adapter identity check runs before that wait. The proposed regression
and fix passed a patch applicability check (ca01d958). They are held
outside the build inputs until the existing verification runs finish.
No new Rust pass or comparison credit is claimed.

### Consume provider probes after discovery

The earlier batch (e71acd62) passed 37 isolated cases, including
offline_node_history_import_resumes_shutdown_once and
desktop_worker_sharing_refresh_preserves_terminal_denial. Both check
that private events stay off the socket. The final freshness check
failed because application.rs changed for seven reviews. The provider
cache contract passed separately (48b2684f).

Rust now checks the adapter instance and caller visibility when the
route consumes the listing after paired discovery and account reads.
The new test changes registrations between probing and consumption.
It checks removal, transfer, replacement under the same owner, the
order of unchanged rows and the next caller's authentication result.
The offline comparison above used the same reference inputs, verified
again in 4ef6c20e along with strict OpenSpec validation. Native preflight
passed for 545 sources (efbce2e6). The new warm regression and frozen
binary checks still need confirmed results. No review credit added.

The separate contract inventory audit passed (3906d721) with 1,021
verified declarations and 3,786 pending requirements. Inventory and
matrix checks preserved all 754 public mappings and both private
exclusions (e375fb79). The review gate failed with 57 stale reviews
and 15 of 1,304 green squares.

### Match the three desktop connections in the private worker comparison

The offline TypeScript replay (54a3e336) admitted both matching and
stale shutdown checkpoints. The Rust importer requires the request,
marker and shutdown turn IDs to agree. The binary regression imports
twice and checks the stale marker remains untouched.

The existing TypeScript worker replay skipped the terminal-only desktop
in the Rust binary fixture. The matched replay (eda66b28) now includes
that connection between the original and replacement desktops. The
terminal-only desktop returned no workers. The replacement appeared
before registering files because TypeScript still used the original
socket's registration. The second account saw no workers and terminal
access stayed denied. These fixtures exercise the startup selector
and worker listing with synthetic state and sockets disabled.

Rust retains file registration only for the same client ID. The worker
list also checks the active credential and owner. See 50034ac6 and
65b7d4ed. Reference scripts and input hashes are under
`.jait/artifacts/gateway-rust/private478`. Both reviews still require
fresh binary evidence for the comparison and its separate exclusion.
Neither event gains broadcast credit.

### Session response headers and approval replay

The six TypeScript handlers omitted Cache-Control on all 16 Fastify
requests (769b7cbb). The fixture injected synthetic accounts and
services into the extracted handlers. It checked the returned bodies,
including empty and populated lists, unread counts, loop histories,
idle and queued runtime states, and missing or foreign stream denials.
Foreign runtime and loop requests made no snapshot or history reads.

The earlier replay manifest no longer matched Rust routes/chat.rs.
After checking the current dispatch (5f343fe9), the isolated replay
ran with a fresh manifest (dd151177). Both TypeScript projections
forwarded the malformed approval and later token through cursor 3
in all 68 cases. Only the 34 starting at cursor zero match the
binary regression directly. The reconnect cases are reference only.

See .jait/artifacts/gateway-rust/session479 for both manifests.
The mapped session test checks an empty streaming list. Verifying
the populated case also requires the binary_thread_routes test
chat_actions::streaming_lists_are_private_during_and_after_a_turn
(e912e127, 63b6d336). No review credit added pending binary evidence.

### Owner instruction reads after the prompt registry changed

The offline reference in .jait/artifacts/gateway-rust/prompt480
ran the current TypeScript loader with an in-memory file and a
synthetic home (93f82b6f). Its UTF-8 read returned all 4,194,304 bytes
before truncation to 12,000 code units plus the marker. It returned
🌏ok after replacement with a 128,197-byte whitespace-padded file
and null after deletion. These match the binary_prompt_instructions
assertions. Rust uses an 8,192-byte buffer, retains the bounded prefix
and drains remaining input to detect late read errors. The advantage
is bounded retained data, not fewer bytes read.

All three files matched matrix-local. Four historical reports matched
those inputs but lacked verified status. None supplied review credit.
The populated streaming fixture also matched the snapshot (4d92eb64).

### Pending consent reads and authentication timing

The offline Node fixture ran the four GET handlers, preHandler and
requireAuth with synthetic token verification, access and consent
storage (.jait/artifacts/gateway-rust/consent481, cc1aed8f). Node is
the gateway start runtime. Pending, count, session and detail returned
the expected bodies across pending and cleared states. None of the
11 successful responses included Cache-Control. The nine denials
made no handler reads. Clearing the synthetic list models the state
after approval and does not exercise the approval action itself.

Bun 1.3.10 failed the additional no-read assertion even after using
the extracted requireAuth and allowing a turn of the event loop.
The unauthenticated detail request returned 401 with login_required,
but the injected handler called getRequest. The original shared
counter attributed this late read to the next request (a3264bd3).
This is a fixture runtime difference. No disclosure was observed.

The Rust route sets private, no-store for successful reads. The
approve-all binary case checks all four headers and cleared lists
(cd74dfcb, 7ef2bfc2). All four review scopes matched the frozen
files. No credit added pending verified binary evidence.

### Consent policy, saved approvals, session approval and trust

The offline Fastify fixture in .jait/artifacts/gateway-rust/state482
includes the server onRequest hook and consent preHandler. It uses
synthetic user records, token verification, permissions, approvals
and trust state. Node passed 28 requests (5e947d9d). All 15 successes
omitted Cache-Control, including both owners' policy and trust reads,
empty and populated approval lists and the three session approval
states. All 13 denials skipped handler reads. These checks inject
state rather than performing writes.

Bun's additional check failed (6e667949). With the server hook the
anonymous detail case passed, but a token for a removed account
received 401 and still triggered a saved approval lookup in the
fixture. The response contained only login_required. This does not
establish a production disclosure or a Rust advantage. Rust checks
stored user existence in require_user (857ccc0a). The current
binary_state_consent test checks anonymous and foreign accounts
but does not directly cover this removed account case.

The four state comparison files still matched the snapshot. A
concurrent chat.rs provider selection change affected 11 other
review inputs (68d83e2f, ad5d4e5c). Whole-file snapshot validation
is still required. No review renewed from that batch.

### Removed account regression and snapshot scope

The eight review checker tests passed (7425ba80), including the
whole-file check after a scoped match. The live comparison against
matrix-batch-hsy9w3xc found 57 stale reviews across 34 distinct cases
(379a68c9). Only src/routes/chat.rs had changed among reviewed inputs
since the freeze, affecting 11 reviews. The prompt and consent reference
hashes still matched.

An in-memory preview of the staged test in removed483/regression.rs
added no stale rows but would invalidate four more frozen comparisons.
Keep it separate until the binary run ends. The scenario passed strict
OpenSpec validation (cfb96c60). Its binary result remains unverified.
No review or deployment change.

### Saved tool approvals after account removal

Both provider listing regressions passed (d4a2a2cc). The larger
matrix run timed out before build admission (62327912, exit 75).
The shared queue had competing jobs including paired-sync and a
library test check (ccdcfe67, 953bb1ea). No job was interrupted.

Added removed_account_cannot_read_saved_tool_approvals to the
isolated binary fixture. It saves one approval, checks the private
response, removes the synthetic account from its fixture database
and expects the same denial for the old token and anonymous access.
Stable rustfmt passed (1481d48b). Nightly lacked rustfmt.

The offline Node comparison (b4e04a82) passed 16 successful and
15 denied requests. Disabling the simulated owner preserved the
injected approval but the same token returned 401 login_required.
No denied request reached a handler read. The fixture used injected
authentication and storage, and no response carried Cache-Control.
The Rust comparison still needs verified binary evidence (b4ac05d1).
No credit awarded.

Native preflight passed all 545 sources (82160e57). Separate contract
inventory validation passed (f71b4c7a) with 3,786 requirements pending.

### Prompt reader comparison and private event checks

The saved approval batch b4ac05d1 exited 75 before admission.
The full queue wait expired before any test ran. Both reference
manifests matched the checkout (986df56f).

The independent warm prompt library run passed all ten tests
(fa291e40). Rust bounded retained capacity on the 4 MiB input,
matched whole-file decoding across five chunk sizes and discarded
a truncated prefix after a late read failure. The offline Node
loader returned the same prefix and marker after reading all 4 MiB.
Replacement and deletion also matched the expected results.

The six selected cases (d040d5ee) include both private exclusions.
The shutdown test checks history, replay and socket frames. The
desktop test rejects worker change notifications during refresh
and the quiet interval (c93930a3). Neither earns broadcast credit.
The binary batch 2b59c8e3 still needs a verified result before
review renewal. Manual writes remain disabled.

### Email draft inventory ownership

The exact client list missed the web client's POST /api/email/draft
(87e984eb). The inventory now also requires the email client file,
native-tested status and the named Rust ownership test. All 65 tests
passed (c8965673). In-memory checks rejected missing, duplicate,
unrelated, wrong-method and untested entries. Strict OpenSpec passed
(56a6855e).

The web client posts the draft request. The Rust fixture checks that
anonymous responses omit private fields and that a foreign account
looks identical to an absent one (cc345c4c). This source comparison
does not establish a binary pass or an advantage. The six-case batch
does not include email. No credit awarded.

Native preflight passed all 545 sources (b63a9853). Separate contract
inventory validation passed (04f3c90a) with 3,786 requirements pending.

The API inventory check, matrix generation and matrix check passed
(3e0e637c). All 754 public mappings and both private exclusions remain.
The matrix shows 15 of 1,304 green (eb0c5bcb). The subsequent review
check failed on stale evidence, including the jobs provider route.
The earlier isolated email pass used a different fixture digest
(13ba3b6a), so it cannot verify the current draft assertions.

### Two matching offline comparisons

The audit of 134 verified snapshot batches found exact matches for
two of 57 stale reviews (c4ebe34d). In matrix-batch-wzp8iv_k the
003 floor plan and 006 browser profile logs both show a pass. The
report, logs and all 12 listed input hashes matched (00aede94).
This verifies saved results without rerunning the binaries.

The offline browser replay used the TypeScript authentication hook
and a synthetic account. Malformed JSON and one byte over 25 MiB
returned 400 and 413 without a cache header. The invalid action and
exact-limit controls both returned 400 with no-store. Rust rejects
malformed JSON and oversized bodies at its own 64 KiB limit with
400 and no-store, leaving profile state unchanged.

The TypeScript floor plan tool used the session folder when the
root was omitted. A blank root failed before the injected status
service ran (9682fa8a). The approved Rust binary requests returned
identical status for omitted and blank roots and rejected a different
root. Only tools_mount.rs had drifted for this comparison.

Hold both review updates until the six-case run releases its inputs.

The interrupted run 2b59c8e3 left no report. The snapshot lock was
released and both recorded processes were gone (0a290baf, cf22eb9e).
Rechecked the saved Rust evidence under the lock and renewed only
POST /api/tools/execute and POST /api/browser-profiles. The execution
references point to the comparison replays and evidence checks above.
The original Rust report is matrix-batch-wzp8iv_k/report.json.

Generation and matrix verification passed (870fe23b). Green squares
rose from 15 to 17 of 1,304 with 754 public mappings and both private
exclusions intact. All nine mapping checks passed (cf22eb9e). The
review gate still failed with 55 stale entries, down from 57. Neither
renewed entry appeared there. No deployment or manual write change.
The seven-case run b7270245 includes the current email fixture.

### Ownership checks and duplicate activity delivery

All seven individual cases passed in matrix-batch-b3nmbfj1 (b7270245).
The report and logs agree and the six Rust fixture files matched the
checkout (ca5e089e). This includes email draft ownership, denial after
account removal, consent and trust reads, owner instruction reloads,
both private exclusions and the disabled manual writer after approval.
The batch failed verification because ws.rs changed after the freeze
for five reviewed items. No review renewed and no broadcast credit.

The isolated TypeScript replay (7cd21417) sent two activity events to
the owner with a stored membership, one to a current member and none
to an outsider or revoked member. There were no background fetches.
The project service prepends the owner to the membership list and
the server delivers once per entry. Rust uses SQL UNION and checks
socket recipients against a set (c42bcbd7, d0057345). The new binary
run must confirm delivery before renewing the three activity reviews.

Matrix generation and checking retained 754 public mappings and two
private exclusions at 17 of 1,304 green. Review validation still
failed with 55 stale entries (ca5e089e, e6d30194).

### Exact prompt selection and separate migration checks

The offline batch matrix-batch-35m7691t failed (1edddf73, 9f4f33cd).
The runner uses --exact and owner_instruction_file selected zero tests.
The other four passed individually. No credit from this report. The
replacement run uses the full function name from the prompt fixture.

The current prompt, removed-account and activity manifests passed
(601fe2c3). The older state482 manifest predates the new account test
and was excluded. The isolated prompt replay read 4,194,304 and
128,197 bytes and passed prefix, replacement and deletion checks.
All eight candidate reviews matched the frozen files at inspection
(59408169). Renewal still requires a verified report and fresh checks.

Native preflight passed for 545 sources (9f4f33cd). The first coverage
receipt had no reliable exit code (12f7d044). Separate contract coverage
passed with explicit exit zero (b1e724a3), with 1,021 verified declarations
and 3,786 pending requirements. Full parity remains open. Matrix generation
and checking passed with 754 public mappings and both private exclusions
(018f464d). Review validation failed on 55 stale entries. The counter
remains 17 of 1,304 green. Manual writes remain disabled.

### Exact prompt case and job cache comparisons

The corrected prompt, consent and activity cases all passed individually
(134e3651, 809008bf). The matrix-batch-6nqw0w3h report stayed unverified.
Changes to team_execution.rs, node_ws.rs and chat.rs affected 13 review
entries during the run. The next snapshot failed its copy consistency
check before testing (f91247df). Neither run earned credit.

Five offline jobs handler replays passed with sockets blocked (643b2c76).
All 15 responses matched the earlier fixture outputs (dbf01034). The
TypeScript handlers omitted Cache-Control on job lists, details, providers,
run history and individual runs. The Rust routes check account existence
and set private, no-store on successful reads (0feaedfb, e8f9c46c).
The history comparison also needs the separate restart case for populated
and empty pages (5917b720). The new seven-case batch includes it.

Matrix generation and checking passed at 17 of 1,304 green with 754 public
mappings and two private exclusions (62e9e32a). Review validation failed
with the same 55 stale entries. No fingerprints changed.

### Job cache verification after fixture edits

All seven cases passed individually (57f45d58), but five fixture files
changed during the run (1a4adf3b). The matrix-batch-uncgdk0s report says
verified=false. It cannot renew any review.

All five job cache changes passed strict offline OpenSpec validation
(feb465c7) after the earlier timeout. The narrower binary run covers
list, detail, providers and history, including pages after restart.
Their four dependencies matched the refreshed snapshot and the prior
review inputs (622a7a57). All 11 reference responses omitted Cache-Control.
The Rust routes require a stored user and return private, no-store on
successful reads (bda913e2). Single-run detail needs a separate suite.

Generation and checking retained 754 public mappings and both private
exclusions (50e45a73). Review validation failed with 56 stale entries.
Changes to binary_ws_remote_ops.rs invalidated the generate-title review
(1d6d32ab), leaving 16 of 1,304 green. No credit was added.

### Queue admission and owner rename during paired startup

The two jobs cases passed individually (9ecdc188). Four fixtures changed
during the run (3208e2b3). The build stage took 357 seconds, including
0.64 seconds in Cargo. Admitting the matrix command through the project
Rust queue before freezing cut the next build stage to 69 seconds, with
67 seconds in Cargo. All four cases passed individually (6a72ef7e).
A consent manager edit invalidated matrix-batch-3u936c6b (d6cba9e2).
Neither report qualifies for review credit.

The socket-blocked TypeScript fixture retained the owner's title but sent
the remote prompt after the rename and then stopped the session (f39a9a8e).
Rust checks the turn again and retains the original socket check for
cleanup (9b9d8df7, 4d485bf6). The changed fixture uses the shared isolated
launcher and still expects stop-session immediately after the rename
(5b0d7dc3, 14f1387f). Strict OpenSpec validation passed (279301df).

Native preflight passed for 545 sources (40b3e17e). Separate contract
inventory validation passed with 1,021 verified declarations and 3,786
pending requirements (3d2b9e87). All 18 inventory tests passed (5d5b8c34).
Matrix generation and checking retained 754 public mappings and both
private exclusions (e7efba9d). Archived project access and project list
reviews expired. Review validation failed with 58 stale and 14 of 1,304
green. Full migration remains blocked.

### Protect the paired title launcher and renew bounded owner instructions

The frozen report matrix-batch-npolo779 verified all three cases (cc19a738).
The paired title review now pins tests/support/gateway.rs as well as the
fixture. After an owner rename Rust stopped the temporary session immediately.
The offline TypeScript replay sent a turn before stopping (f39a9a8e).
The owner instructions replay read all 4,194,304 bytes before trimming
(5777657f). Rust kept the same 12,000 UTF-16 units with bounded storage,
then reloaded a replacement and respected deletion. Strict validation passed.

The job run and session change test passed in that snapshot. Live auth.rs
and jobs.rs changed afterward (f8d8c206), so neither cache review was
renewed. Six socket-blocked references returned 18 responses without a
Cache-Control header (a2c11d11). Session change validation passed (f22b34d5).

Matrix generation and checking passed (c8dfce9e) with 754 public mappings
and two private exclusions. Both renewed reviews passed. Five GitHub App
reviews expired after agent_github_apps.rs changed. Review validation
failed with 61 stale entries and 11 of 1,304 green (9117fe6f, 9308e449,
72cdcd5b). Native preflight passed for 545 sources (9117fe6f). Separate
contract inventory validation passed with 1,021 verified declarations
and 3,786 pending requirements (6eb014d2). Migration remains blocked.

### Verify job and session change cache protection after URL decoding changed

All three offline cases passed in matrix-batch-hg51ok5a (5005d969),
including empty history pages after restart. The 18 socket-blocked
reference responses (a2c11d11) lacked Cache-Control. Rust sent private,
no-store on successful job list, detail, providers, history, individual
run and recorded change reads. The replay hashes matched (a35112f8).
All six reviews matched the frozen files and passed after renewal
(597866c4, 8ee44a36). Matrix generation and checking retained 754 public
mappings and two private exclusions. Green increased from 11 to 17 of
1,304. Review validation still failed with 55 stale entries.

### Check ownership after decoding GitHub App agent IDs

The offline Fastify replay used signed fixture accounts and a local
service stub. All 21 responses lacked Cache-Control (56b46c69). Encoded
owner reads succeeded. Other owners and the twice-encoded identifier
received 404 without a connection read. Only a valid callback with a
code performed the simulated exchange. All six specifications passed
strict validation (dc3ed901, a3d426fc). The Rust regression preserves
the plain path checks and adds equivalent and denied encoded paths
(8ee44a36). Both isolated cases are pending. No new GitHub credit.

Native preflight passed for 545 sources (f589bf5e). Contract inventory
passed separately with 1,021 verified declarations and 3,786 pending
requirements (88474731). Matrix consistency and whitespace checks
passed after the fixture change (3a002c81). Migration remains blocked.

Both isolated GitHub cases passed with unchanged inputs in
matrix-batch-lhagzaio (a7da57d3). The owner could read the encoded
connection. Another account and the twice-encoded path received
non-cacheable 404s. The offline evidence matched (57e91f70), and
all four Rust inputs matched the frozen batch (1ae3ca72). The five
renewed cache reviews now include routes/auth.rs. Matrix generation
and checking preserved all 754 public mappings and both private
exclusions. Green rose from 17 to 22 of 1,304. The review gate
still failed on 50 other comparisons. Manual writes remain disabled.

### Recheck consent and profile evidence after the authentication change

Native preflight matched all 545 sources (428f592c). The separate
contract inventory passed with 1,021 verified declarations (739bd9ca).
Strict parity failed with 3,786 requirements open (0e07b678).

The foreign-decision specification now includes replay by the original
owner and passed strict validation (67faee13). The staged test passed
formatting (e7115066). Neither check proves the binary behavior.

The offline TypeScript profile replay used Fastify injection, signed
fixture identities and an in-memory profile service (a1be4f02). Neither
list, the saved profile, nor the foreign and deleted 404 responses
included Cache-Control. The route and authentication source hashes
matched before and after the replay. Both reviews still need a fresh
Rust run after auth.rs changed. No credit was added. Manual writes
remain disabled.

Matrix generation and checking passed with 754 public mappings and both
private exclusions (0a1b7376). Green fell from 22 to 10 of 1,304 after
the authentication change. The review gate failed (035e2ad2). Its drift
check mapped 62 stale comparisons to 34 distinct test cases (6637bf08).

The offline login replay (ead4bd96) injected the three raw JSON bodies
from binary_auth.rs into the TypeScript route. Each reached the stub
verifier with the final values, including the escaped password key.
An empty object stopped before verification. The stub always rejected
credentials. The check proves parsing behavior only. Login credit
remains on hold for the current Rust binary.

### Verify who can consume a pending manual approval

All 14 warm staging checks passed (7aeb48ae), including cancellation,
owner transfer, and stored owner revalidation after lock admission.
The original two isolated cases passed individually (3432b37f), but
matrix-batch-epzrv89q recorded verified=false after review inputs
changed. The batch cannot support a comparison renewal.

The updated binary fixture (e547afb6) sends the real request ID from
a second signed-in account. It checks for a 404, the same pending
request, an unfinished call, unchanged bytes and no connection. It
then requires one owner approval and a 404 on owner replay. The offline
TypeScript route also rejected the other account and allowed one owner
decision. That behavior alone earns no advantage. Manual writes remain
disabled.

Formatting passed with the installed edition 2024 formatter (cff4533e).
Native preflight matched all 545 sources (5507a122). The seven-case
offline run (5be84779) covers the new fixture and tests behind twelve
stale comparisons (4b13db4a). No review was renewed pending verification.

Contract inventory passed separately (e0a469e5). Strict parity remains
blocked by 3,457 pending declarations and 329 source reviews. Matrix
generation, consistency and nine mapping checks passed (62144553).
All 754 public mappings and both private exclusions remain. Green stayed
at 10 of 1,304. The five TypeScript files in the twelve pending reviews
still matched their recorded hashes (a73b0cea).

### Check remote manual URL validation before review

The audit lists 15 UTCP declarations and three source reviews as pending
(49538f11). For utcp-bridge.test.ts line 169, the offline policy replay
(0978a304) used the extracted TypeScript validator with its actual host
guard and sensitive-key helper. It accepted public HTTPS and rejected
public HTTP, a private IP, disallowed loopback, an API key query and
an API key variable. It also accepted a synthetic access token in a URL
fragment. This concerns validation only. HTTP clients omit fragments
from requests. All three source hashes matched before and after.

The staged Rust regression (6b1a5ea4) passed formatting. It checks both
descriptor validation and review digest creation. No binary, parity
or matrix credit follows from staging the test.

Strict OpenSpec validation passed (28e868ea). The staged test uses the
same six URLs as the reference and disables loopback. Only the URL varies
within a single valid tool shape. The seventh case adds a fragment to
the accepted HTTPS control. Both checks use the same descriptor parser,
so the digest assertion checks propagation of rejection (5bc43f77).

The contract audit requires a Rust case under tests/contract/ and a
passing TypeScript-backend case report (d0ed8314). No matching Rust
registration was found by declaration ID, title or validator name
(0e98b799). The native regression and offline replay cannot satisfy
that gate on their own. The declaration remains pending.

### Recheck manual approval and remote URL rejection

All seven isolated cases passed individually (5be84779), including
the other account's rejected approval, one owner approval and denied
replay. The runner correctly rejected matrix-batch-6jdzbqd9 at its
final review check (60680fd8). Only src/routes/consent.rs differed
across the reviewed inputs, affecting seven rows.
The earlier snapshot used a795ca28. The new test helper is under
cfg(test) in 24ef0e87 (654496a9). All twelve renewals remain pending.

Applied the formatted utcp_intake_remote_urls_before_digest regression
to discovery.rs after checking both file hashes. The resulting source
matches 5fd91339 and passes git diff --check (654496a9). Warm URL and
ownership checks (186cb846) and a fresh isolated batch (1b39ff1b) are
pending. Manual writes remain disabled.

Native preflight matched all 545 sources (f0370434). The separate
contract inventory validated 1,021 declarations with 3,786 requirements
open (854b51ba). Nine mapping tests, inventory, matrix regeneration
and consistency passed (43875bb6). Both counters retained their totals
(24062315, 22c6e7c7). There are 754 public mappings, two private
exclusions and 10 green squares out of 1,304.

The binary checks a second account, one owner approval and replay on
the HTTP route. The call ends at the registry's unknown-tool response
(24062315, 73096136). The TypeScript route also checks access before
approval (3e012396). This comparison gives no advantage for ownership.
The staged Rust test separately exercises the authenticated ownership
lease and rejects implicit, permanent and transferred-owner approvals
(c846b754, 3e012396). No runtime caller of begin_add was found outside
stage_add.rs (73096136). Neither result proves an end-to-end write.

Warm run 186cb846 passed all 53 tests on the URL and staged approval
paths. The public HTTPS control produced a digest. The five prohibited
targets and the synthetic token fragment failed validation and produced
no digest. The offline TypeScript policy accepted the fragment. Rust
also required individual consent, checked cancellation during and after
lock admission and revalidated the stored owner. Manual writes remain
disabled. The isolated binary batch and contract evidence remain open.

### Recheck eleven private reads and login parsing

The seven isolated cases in matrix-batch-l79ln8xx passed with unchanged
inputs (1b39ff1b). The owner could approve once, another account could
not consume the request, and the manual write remained unavailable.
The staged ownership checks still do not prove a successful write.

All 18 reviewed files matched the batch, including the five unchanged
TypeScript inputs (cb33beb2). The Rust login case rejected duplicate
credentials and the eleven consent, trust and profile reads protected
private responses from caching. The offline handlers took the final
credential values or omitted the cache directive, respectively.
The twelve renewed reviews passed. Generation and checking retained
754 public mappings and two private exclusions (945b4025). Green rose
from 10 to 22 of 1,304 (f3ccc2ff). The review gate failed on 50 other
entries. Strict parity remains blocked by 3,786 requirements.

### Recheck 50 comparisons against one frozen gateway

The affected run passed 30 isolated cases (ad6727c1). The active stream,
valid saved UTCP owner (e902f2c5) and pending owner password prompt
(976f9a0a) passed on the same input manifest. All 126 reviewed files
matched live source, including 48 unchanged TypeScript inputs. Each
mapped case and both exclusion tests passed before renewal (9359b44c).

- The private controls admitted a stale shutdown marker and retained an
  old worker registration across replacement. Rust checks the turn and
  client identity. Neither private event earns broadcast credit
  (9d6a65c0, df8d8551, 73ca742a).
- The TypeScript reader selected the last duplicate UTCP owner and
  denied five management calls without fetching or writing (e02fdef8).
  Rust rejected ambiguous ownership before discovery. A valid owner
  still recovered reviewed tools. Manual writes remain disabled.
- Project controls exposed archived access, duplicate activity and
  last-value selection (2c08edb8, ec7dfc2b, 732bb578). Paired and
  Floorplan controls showed replacement loss, a prompt after rename,
  a lost save, overlapping scans and copied HTML time (cffe40c6,
  e24e5ec4).
- Rechecked question visibility, tied search results, meeting access,
  persona identity and invalid stored messages against pinned controls
  (9e2b2b7a, 40981429, aabb81d0). For session replay, only the 34
  zero-cursor examples directly match the two Rust endpoints
  (dd151177, 200e325e).
- The offline GitHub App, job, change, session and secret responses
  lacked cache protection (da29fe35, c5308682, fa26b9ed, d4594db1,
  a28f1d3e). The additional populated cases verified owner privacy
  beyond the empty lists.

Regeneration, consistency and review checks passed (b7054f96).
Green rose from 22 to 72 of 1,304. All 754 public mappings and both
private exclusions remain. The 3,786 pending contract requirements
still block migration.

### Secret metadata and pending prompts

Both authenticated reads in `routes/secrets.ts` omitted Cache-Control
in the offline comparison (7dfe0e92). Four reads covered empty,
populated, filtered and other-account lists. Three covered an empty
request list, a session-filtered owner prompt and another account’s
empty result. Rust sends `private, no-store` on all seven responses.
This comparison covers successful reads only.

All seven inputs matched the isolated list and terminal prompt reports
(ad6727c1 and 976f9a0a). Review validation passed (a1c0809a) and
native preflight matched 545 sources. The matrix reached 73 of 1,304
with 754 public mappings and both private exclusions (512dd5a8).
All nine matrix tests passed (6dfc61ee). Manual writes remain disabled.

### Cache protection across profile and trust reads

The offline TypeScript handlers omitted Cache-Control on five profile
responses and four trust responses (d1ec93e8). Rust sends `private, no-store`
on both GET handlers in each file. The profile fixture checked the owner's
saved list and detail, another account's empty list and matching 404 bodies
for foreign and deleted profiles. The trust fixtures checked lists and
individual actions before and after a reset. This comparison covers reads only.

The isolated run (1b39ff1b) passed `assistant_profiles_are_persistent_and_owner_scoped`,
`state_trust_and_consent_routes_are_owned_through_the_binary` and
`session_move_trust_and_project_search_through_the_binary`. All five profile
inputs and seven trust inputs matched the report. Nine matrix tests and
review validation passed (366bd18d). The two source reviews raised the count
to 75 of 1,304 with both private exclusions intact.

Native preflight matched 545 sources (7dfe0e92). The separate contract
inventory passed (fd622c42), with 3,786 requirements still blocking migration.
Manual writes remain disabled.

### Verify Floorplan concurrency at the route and service boundaries

The offline replay (24d88397) ran the TypeScript save handler with an
in-memory store. Sequential saves kept both IDs. Concurrent calls both
read an empty list and returned success, but only the second ID survived.
The Rust binary kept all 16 IDs across two spellings of the same path.
The list on disk matched the subsequent authenticated read.

With simulated scripts, a second scan changed the TypeScript build's
cache generation from one to two. Rust held generation one through build
completion, let another project scan and then ran the queued scan.
The binary checks (ad6727c1, matrix-batch-hmt_cys6) matched all seven
route inputs and 21 service inputs (d47541b3). The scripts were stand-ins,
so neither bundled script earns credit. Nine matrix tests and native
preflight passed. The separate contract audit (fd622c42) still leaves
3,786 requirements open. Manual writes remain disabled.

### Archived project visibility on the project list

The TypeScript GET handler and its two list methods returned active and
archived projects to both the owner and a member. Only the owner could
manage them. An unrelated account saw neither. This offline control used
in-memory query and identity stand-ins (d0ab4c9a) and agrees with the
authenticated HTTP reference (6cb52ab3).

The isolated Rust binary returned 200 for both archived lists. Only the
owner's response contained the project ID. The five reviewed files still
match the passing membership regression in matrix-batch-hmt_cys6
(ad6727c1, checked in a235410e). This source review covers the archived
status on GET /api/projects only. Native preflight and nine matrix tests
passed. Strict contract parity still has 3,786 pending requirements.
Manual writes remain disabled.

### Cache protection across scheduled job reads

All five TypeScript GET handlers returned owner data without a cache
directive in the offline replay (04865487). With synthetic identities
and in-memory services, the other account received two empty lists and
three 404s. Neither denied run request read the run store.

Rust sends `private, no-store` on these successful reads. The isolated
`jobs_routes_through_the_binary` covered providers, lists, details and
history. `job_single_run_and_session_change_routes_work_through_the_binary`
covered individual runs. Both passed in ad6727c1. All five inputs matched
the frozen report, native preflight passed and nine matrix checks passed
(5f8a83bf). This review covers successful reads only.

The stale worker listing belongs to the separate file registration lookup
in ws.ts. The TypeScript node manager already switches client IDs and
resets capabilities on replacement, so it earns no source comparison here.
Both private events remain excluded. Manual writes remain disabled.

### GitHub App reads and callback redirects

The offline TypeScript handlers omitted a cache directive on five reads
and three redirects (c4e4df3e). The reads covered empty and populated
connection and intake lists and an empty agent connection. Both versions
returned the same redirect destinations for invalid state, missing code
and successful setup. Only successful setup exchanged a code.

Rust sent no-store on all eight responses in the isolated
`agent_github_app_routes_and_intake_work_through_the_binary` case
(ad6727c1). The frozen manifest and all six review files matched the
report and live inputs. Native preflight and nine mapping checks passed
(d1347fe6). This adds one source review. The interface reviews retain
their existing scope. Contract inventory passed with 3,786 requirements
pending (fd622c42). Manual writes remain disabled.

### Cache protection across seven consent reads

The offline replay used synthetic identities and an in-memory access
check (adfa3f08). The TypeScript handlers omitted cache directives on
25 successful reads. The access check returned 404 on nine requests
for another account’s session or request.

Rust returned `private, no-store` on successful policy, saved approval,
session approval status, pending list, session list, count and request
reads. The refreshed isolated run (18c303c1, matrix-batch-jeh4qz9_)
passed both `state_trust_and_consent_routes_are_owned_through_the_binary`
and `consent_approve_all_resolves_the_pending_request_through_the_binary`.
Both logs and all seven live and frozen inputs matched (dcd0b4ff).
This source review covers successful reads only. Manual writes remain
disabled.

Native preflight and nine mapping checks passed (f7492939). The separate
contract inventory passed with 3,786 requirements pending (cd160e09).

The matrix correctly kept the source blue (3c3c53d7). The native ledger
still marks `routes/consent.ts` partial. The read checks do not verify
production mounting or the complete decision and audit behavior. The
comparison stays in this log pending full review. The seven existing
interface reviews and the native ledger remain unchanged.

### OpenCode Go translated request size

The offline TypeScript adapter sent a 103-byte body to the mock transport
for a 61-byte message containing `é` (04472236). The Rust adapter rejected
the translated request at a 102-byte limit without invoking transport.
At 103 bytes it sent the body once, preserved the text and `store: false`,
and returned the mock 409 response (895fb1a9, matrix-batch-b5icpvwr).
This regression covers the adapter with an injected transport. It makes
no claim about live providers or the default request limit.

Native preflight and nine mapping tests passed before a separate file
lookup failed (8e839fac). The corrected lookup confirmed the verified
source entry (f8903bb9). Contract inventory passed separately (a5ce2103)
with 3,786 requirements pending. Manual writes remain disabled.

The manifest and six reviewed inputs matched the isolated run (82c98980).
Matrix generation and checks retained 754 public mappings and both private
exclusions. The adapter review brought the total to 81 of 1,304 green.

### Repository plan reads

In an offline Fastify replay (836ea6f4), the TypeScript handlers omitted
Cache-Control on 18 GET and HEAD responses across empty lists, populated
lists and plan details. Rust now sends no-store for owner reads, anonymous
401 responses and cross-account 404 responses.

The first isolated run (151fbfbd) caught a HEAD request entering creation
and returning 201. Both paths now use the same read decision for GET and
HEAD. The privacy and lifecycle cases passed (25ea0a50, matrix-batch-9tggcpex).
The owner received empty HEAD bodies and the final list matched the single
saved plan. The manifest and ten comparison inputs matched the frozen run.
Only the cache policy earns source credit.

Native preflight and nine mapping tests passed (2ab911b4). Separate contract
inventory passed (0db959ce) with 3,786 requirements pending. Manual writes
remain disabled.

### Repository lists and strategies

The offline TypeScript replay (d21f671f) omitted Cache-Control on all
12 GET and HEAD responses across the owner, another account and an
anonymous reader. Rust now sends no-store on both routes, including
401 and 404 responses. Only this cache policy earns comparative credit.

Four isolated repository and plan tests passed (2ddfb921, matrix-batch-1vzx3fh0).
HEAD returned empty bodies and preserved the list and saved strategy.
The manifest and 14 inputs matched (12cf671c), including the repository
route shared by the plan review. The binary leaves automatic assignment
unset. In a separate in-memory router test (f5142099), only authenticated
GET triggered the callback. HEAD and anonymous requests never did.

Native preflight, inventory and review checks passed (1f732c12), as did
nine mapping tests (722a3095). Separate contract inventory (24db1acd)
still reports 3,786 pending requirements. Manual writes remain disabled.

### Repository todo and proposal lists

Both list aliases now send Cache-Control no-store for owner reads,
anonymous requests (401) and other accounts (404). The offline TypeScript
replay (a4de4723) omitted that header on all 12 GET and HEAD responses.
Only the cache policy earns comparative credit.

Both isolated cases passed (52d43f49, matrix-batch-hky02v_z). Owner HEAD
returned an empty body even with a valid creation message. Both GET lists
still held only the original record. The manifest and ten reviewed inputs
matched (7971997a). Native preflight and nine mapping tests passed
(f2aed235). Separate contract inventory passed (6b30a7b1) with 3,786
requirements pending. Manual writes remain disabled.

### Preserve saved UTCP request templates

The offline TypeScript replay (template535/reference.log) preserved a
custom header on denial and dropped it on one-time approval. All nine
replay inputs and three Rust inputs matched their hashes (88670714).

Rust rejects a matching saved template with custom headers, POST or a
null template before opening consent. If one appears while an approved
replacement waits for the commit lock, validation rejects it and preserves
the saved bytes. An unrelated custom manual leaves a plain target eligible.
All 14 warm staging tests passed (0e2c99fb). This is staging evidence only.
Manual writes remain disabled and no comparative credit was added.

Native preflight and nine mapping tests passed (46727a2e), as did inventory
and review checks (2b5cad24). Separate contract inventory (bf1b746a)
still reports 3,786 pending requirements.

Both isolated cases passed (ef039145, matrix-batch-91wfi782). Listing
required canonical saved approval. One-time owner consent still left
utcp.add_manual unavailable and the file unchanged. The manifest and
five live inputs matched (570b9b43). Matrix generation and checking
(20e6e4c1) retained 754 public mappings, both private exclusions and
84 green squares out of 1,304.

### Preserve saved UTCP discovery fields

A plain replacement now declines a matching manual containing tools,
manual, pendingToolDigest or digest, even when the value is null.
The offline TypeScript replay (c4447392) preserved each field on denial
and dropped it after one-time approval. No background fetches occurred.

All 14 warm staging tests passed (58f9f17c). The new cases checked refusal
before a prompt and after a lock wait, unchanged file bytes and a valid
target alongside an unrelated record. Five live inputs matched the frozen
manifest fa05cb1b5814 before the next staging edit (5b4474a7).

Native preflight and nine mapping tests passed (4c76b280). The separate
contract audit (f5ac2e84) still listed 3,786 pending requirements.
Inventory, review checks, matrix generation and verification (af9fa3f4)
retained 754 public mappings, both private exclusions and 84 of 1,304
green squares. This staging change earns no public write credit.

Both isolated cases passed (69ed891b, matrix-batch-7ksvzr7k). Listing
required canonical saved approval and one-time owner consent still left
manual writes unavailable. The verified report matched the frozen
manifest and all five pre-edit inputs (29c68637).

### Preserve saved UTCP template names

The offline TypeScript replay preserved bytes on denial. One-time approval
replaced a different, absent, empty, null or numeric name with manual_0.
A matching name stayed intact. No background fetches occurred.

Rust staging rejects those five mismatches before prompting and after
waiting for the commit lock. All 19 staging and account tests passed
(0be47efb) after the account test used the mutable database worker to
register its authorization hook. Both isolated cases passed (957ba1a3,
inputs checked in 1e4d1360). One-time approval still cannot write a manual.
Native preflight and mapping tests passed. The separate contract audit
(fa4d1e00) still reported 3,786 pending requirements. No write credit.

Matrix regeneration and verification (01eb0287) retained 754 public
mappings, both private exclusions and 84 of 1,304 green squares.

### Keep session tool responses out of caches

GET and HEAD on sessions.list and sessions.status now send private,
no-store after the existing access checks. The isolated TypeScript route
callbacks returned no cache directive across ten requests with synthetic
session data. This comparison concerns cache headers only.

All 13 offline cases passed (aa92b08c, matrix-batch-rtaus1qm), including
owner and second-user reads, anonymous requests, invalid and hidden status
lookups, empty HEAD bodies and both private-event exclusions. All 22 inputs
matched the frozen source (09fa5d29). The change preserved the other
handlers and assertions. Seven affected cases covered 14 existing reviews.

Native preflight and 11 mapping tests passed (5467aadf). The separate
contract inventory still lists 3,786 pending requirements (7151bffc).
Inventory, reviews, matrix regeneration and verification passed (c6cc11aa).
The two cache comparisons bring the count to 86 of 1,304 green squares
with 754 public mappings and both private exclusions retained.

### Protect session details and agent chat previews

GET and HEAD on /api/sessions/:id and /api/sessions/agent-chats now send
private, no-store. The isolated TypeScript callbacks returned no cache
directive in ten requests with synthetic users and sessions. The comparison
covers response caching only.

All 13 offline binary cases passed (4944209c, matrix-batch-jvsu158q).
They checked owner and second-user access, anonymous denials, missing
sessions, empty HEAD bodies and both private-event exclusions. The manifest
and 22 reviewed files matched the frozen build (a63d7889).

Native preflight and 11 mapping tests passed (ada28fe2). The separate
contract audit still lists 3,786 pending requirements (a0ecf5c9).
Inventory, review checks and matrix regeneration and verification passed
(d99d978d). The two new comparisons bring the count to 88 of 1,304 green
squares with 754 public mappings and both private exclusions intact.

### Preserve the saved UTCP API key policy

Rust checks applyApiKeyToTools before consent and again under the commit
lock. Only a missing flag or boolean false qualifies for plain replacement.
Changing between those two states also invalidates the original approval.
In six offline TypeScript cases, denial preserved the bytes and one-time
approval saved false even for active and malformed values (097c1d33).

All 14 warm staging tests passed (fc9e3f94). Both isolated binary checks
passed (8e05e3ee, matrix-batch-w_t5m6ft), including the check that owner
approval leaves the file unchanged. Manual writes remain disabled.

Native preflight and 11 mapping tests passed (a93bc95b). The separate
contract audit lists 3,786 pending requirements (edd5e736). Frozen inputs,
inventory, reviews, matrix regeneration and verification passed (d2683f79).
All 754 public mappings and both private exclusions remain intact. Staging
earned no additional credit. The matrix remains 88 of 1,304 green.

### Keep session state out of caches

Rust sends private, no-store for full and filtered session reads, missing
and inaccessible sessions, and anonymous requests. GET returned the selected
values and HEAD returned no body. The isolated TypeScript callback omitted
Cache-Control in all ten cases (f5a391c7). Credit covers cache policy only.

The first snapshot lacked ScopedFileRoot::open_with_sources (d99bac0c).
The next passed 13 tests but scoped_file.rs changed during verification
(6f8e7e7f). Neither run supplied credit. The expanded run passed all 15
offline cases including floorplan export and update staging (93791854,
matrix-batch-2pita0dw). All 45 reviewed files matched the snapshot and
21 existing reviews were renewed (9ff1b602).

Native preflight and 11 mapping tests passed (065a7f8a). The separate
contract audit still lists 3,786 pending requirements (f149ef0e).

### Protect filtered project state reads

Rust now passes requested keys to the project state service and sends
private, no-store on GET and HEAD, including anonymous and missing project
responses. Repeated and blank key lists select the full state. The offline
TypeScript callback omitted Cache-Control on all ten requests. Only the
cache policy earns credit.

Eight isolated cases passed (c2cd36a4, matrix-batch-c44pfy1r). All 18
reviewed files matched the frozen source, including the two affected
binary fixtures. Eight existing reviews were renewed. Native preflight
and 11 mapping tests passed. Separate contract coverage still has 3,786
pending requirements.

Inventory, review checks and matrix regeneration and verification passed
(342ef443). The matrix reached 90 of 1,304 green with 754 public mappings
and both private exclusions intact.


### Protect project session lists

Rust sends private, no-store for GET and HEAD session lists, including
anonymous and revoked requests. Repeated status keys default to active
sessions even when one key is URL-encoded. The isolated TypeScript
callback omitted Cache-Control on all 14 requests. Only cache policy
qualifies for credit. The ten-case run (54393623) failed the frozen
input check after scoped_file.rs changed and supplied no credit.

### Preserve saved private-network policy during manual staging

The isolated TypeScript callback preserved bytes on denial but saved
false after one-time approval for all six policy fixtures, including an
existing grant. Rust rejects grants and malformed policy values before
asking for consent. After a lock wait it rejects a change between a
missing flag and explicit false in either direction. Unrelated grants
do not prevent staging. No manual write is enabled or credited.

All 14 warm staging tests passed (675e9ed6), including cancellation and
fresh owner checks under the lock. Native preflight and all 11 mapping
tests passed (11703264). The separate coverage audit (eb635be8) still
reports 3,786 pending requirements.

Eleven offline cases passed (558b1d16, matrix-batch-sq1orupf), including
the disabled manual write after owner approval. All 29 files matched
at first (f607eb46). The review writer then detected a prompt loader
edit and stopped before changing any reviews (069ec2de).

### Protect project member lists

GET and HEAD now use the same accessible-project lookup. The private
read wrapper covers both methods, including failures. Only the cache
policy is under comparison. The isolated TypeScript callback omitted
Cache-Control on all ten requests (6d38b1c6).

The concurrent prompt change delegates file opening to a callback.
The decoder still reads 8 KiB chunks. The TypeScript reference reads
the whole file before truncation, as in cycle 220. The selected regression
checks a 4 MiB input, retained capacity, replacement and deletion.

Native preflight, formatting and 11 mapping tests passed (aed3bbdf).
The separate contract audit still lists 3,786 pending requirements
(b910e092).

The 12-case run (f3446aac) failed review verification after formatting
changed the prompt reader and thread tests. It supplied no credit.
The expanded run (96047737, matrix-batch-uupqk6n8) passed all 16 cases,
including all nine affected tests and the disabled manual write check.
All 44 reviewed files matched the frozen build (ccdd4799). The review
covers 16 renewals and two new project cache comparisons.

### Protect project searches and verify the session-list mapping

The previous matrix check (a7f2f009) produced 91 green squares. The
additional assertion expected 92 and failed. The session-list review
cited the membership test. The mapped state and consent test now checks
the session-list cache policy directly, and the review cites that test.

Rust sends `private, no-store` on GET and HEAD project searches, including
empty responses and anonymous denials. The isolated TypeScript callback
omitted Cache-Control on all twelve requests (9ebe9420). Only cache
protection earns credit. Repeated search keys still yield empty results.

All ten offline cases passed (2621a855, matrix-batch-51t7ejt4), including
both session tests and the disabled manual write after approval. The
review check matched 20 frozen files across 13 renewals and the new
search comparison (8e5e8835). Native preflight and 11 mapping tests
passed (6fe2f193). The separate audit (8fd4a4ed) verified 1,021
declarations and left 3,786 requirements pending. Migration stays blocked.

Inventory and review checks passed with no stale reviews (13b6713d).
Regeneration and the independent matrix check confirmed 93 of 1,304
green squares, 754 public mappings and two private exclusions.

### Protect last active project reads

GET and HEAD now share the authenticated selection lookup. Rust sends
`private, no-store` for the selected project, an empty selection under
another account and anonymous denials. HEAD returns no body. The isolated
TypeScript callback omitted Cache-Control on all six requests (e8764b97).
Only the cache policy earns comparative credit.

Strict OpenSpec validation passed (ad2a405f), as did native preflight
and 11 mapping tests (fc4d6605). The separate coverage audit (9416aa16)
verified 1,021 declarations and left 3,786 requirements pending.

All 12 offline cases passed (57c992c6, matrix-batch-vsc7s2x8), including
the disabled manual write after approval. All 14 reviewed files matched
the frozen build and all five tests for nine affected reviews passed
(3d35154a).

Inventory and matrix checks passed (7329453e) at 94 of 1,304 green
squares with 754 public mappings and two private exclusions.

### Protect archived project reads

Rust now sends `private, no-store` on GET and HEAD for an owner's
archived projects, another user's empty list and anonymous denials.
HEAD preserves the status and returns no body. The isolated TypeScript
callback omitted Cache-Control on all six requests (25bfe7f4).
Only the cache policy earns comparative credit.

Strict OpenSpec validation passed (a015be67). Native preflight and 11
mapping tests passed (cb4a5f70). The separate coverage audit (27d54ae9)
verified 1,021 declarations with 3,786 requirements still pending.

The first build failed on a missing project search method (830f2450).
After the caller changed to search_local, all 13 offline cases passed
(ec4f0f97, matrix-batch-ii8g2jmu), including project search and disabled
manual writes after approval. All 14 reviewed files matched the frozen
build and all five tests for ten renewed reviews passed (0c212e7a).

Inventory and reviews passed without stale files (bf2f18b8). Regeneration
and the matrix check confirmed 95 of 1,304 green squares, 754 public
mappings and two private exclusions.

### Protect project subtree reads

Rust sends `private, no-store` on GET and HEAD for the owner's subtree,
an unrelated user's 404 and an anonymous 401. HEAD returns an empty body.
The isolated TypeScript callback omitted Cache-Control on all six requests
(02310db9). Only the cache policy earns comparative credit.

Strict OpenSpec validation (59f344ca), formatting (a13a62d6), native
preflight and 11 mapping tests (4dc39538) passed. The separate coverage
audit (96995811) verified 1,021 declarations with 3,786 requirements pending.

All 12 offline cases passed (241a1782, matrix-batch-55hs8v79), including
the check that manual writes stay disabled after consent. All 14 reviewed
files matched the frozen build and all five tests covering the 11 renewed
reviews passed (6ed6daf6).

Inventory and reviews passed with no stale files (0660e38c). Regeneration
and the matrix check confirmed 96 of 1,304 green squares, 754 public
mappings and two private exclusions.

### Protect project detail reads

Rust sends `private, no-store` on project detail GET responses for
owners, members, unrelated accounts and anonymous clients. The isolated
TypeScript callback omitted Cache-Control on all four responses (3fe9806b).
Only the cache policy earns credit. HEAD and remote root probes are unchanged.

Strict OpenSpec validation (04f2a3ca), formatting (fc1eb09e), native
preflight and 11 mapping tests (869c9016) passed. The separate coverage
audit (b5e09877) verified 1,021 declarations with 3,786 requirements pending.

All 12 offline cases passed (297d54ce, matrix-batch-djbwe07w), including
member session privacy and disabled manual writes after consent. All 18
reviewed files matched the frozen build and five passing cases covered
the 15 renewed reviews (1a2f4e35).

Inventory and reviews passed with no stale files (33f19d98). Regeneration
and the matrix check confirmed 97 of 1,304 green squares, 754 public
mappings and two private exclusions.

### Protect Markdown reminder exports

Rust sends `private, no-store` on GET and HEAD for two accounts and on
anonymous denials. The isolated TypeScript callback omitted Cache-Control
on all six requests (4eaea55f). The binary checks cover account isolation,
restart persistence, the Markdown type and filename, and empty HEAD bodies.

Strict OpenSpec validation (86c8fe7f), formatting (d6d06525), native
preflight and 11 mapping tests (ddba06d4) passed. The separate coverage
audit (56ef102c) verified 1,021 declarations with 3,786 requirements pending.

All nine offline cases passed (e91a1bd9, matrix-batch-cwd9yc23), including
disabled manual writes after consent. All five reviewed files matched
the frozen build (65497e73).

Inventory and reviews passed with no stale files (392410d8). Regeneration
and the matrix check confirmed 98 of 1,304 green squares, 754 public
mappings and two private exclusions.

### Protect reminder list responses

Rust sends `private, no-store` on reminder list responses. The isolated
TypeScript callback omitted Cache-Control on six GET and HEAD requests
(3a6b4dfb). Binary checks cover separate accounts and anonymous denials.
After the first nine cases passed (a8af3595), the mapped test gained
cache assertions for successful reads and database failures.

Strict OpenSpec validation (e89f66fb), formatting (6d4a29aa), native
preflight and 11 mapping tests (368ee411) passed. The separate coverage
audit (67ad1751) verified 1,021 declarations with 3,786 requirements pending.

All nine expanded offline cases passed (44b32f67, matrix-batch-3wu9jwvn),
including disabled manual writes after consent. The list and export
reviews share five files that matched the frozen build (650d9638).

Inventory and reviews passed with no stale files (0933edc6). Regeneration
and the matrix check confirmed 99 of 1,304 green squares, 754 public
mappings and two private exclusions.

### Preserve saved UTCP display names

The isolated TypeScript comparison (47e42456) preserved bytes on denial
but replaced `Manual 0` with `manual_0` on one-time approval. Rust rejects
a different, missing or malformed target name before consent and checks
again under the commit lock. Manual writes remain disabled. Internal
staging earns no matrix credit.

Strict OpenSpec (c35c5b56), formatting, 14 warm staging tests (c5a0c095),
native preflight (a6d2e666) and 11 mapping tests (b27c1345) passed.
The separate coverage audit (cc895e73) verified 1,021 declarations
with 3,786 requirements pending.

Eight offline cases passed (c0f6c802, matrix-batch-z82spc4i), including
both private exclusions and disabled writes after approval. The additional
worker case covered a changed test file. TypeScript listed a replacement
using the first socket's registration (ab31a31a). Rust waited for the
replacement to register. All ten worker inputs and four manual inputs
matched the snapshot (f4ba2943). The event stays private.

Inventory, reviews, regeneration and matrix verification passed (3d387f8b).
All 754 public mappings and both private exclusions remain intact,
with 99 of 1,304 squares green.

### Protect calendar account responses

The isolated TypeScript callback omitted Cache-Control on six GET and HEAD
requests (1eff125b). Rust sends private, no-store for the device owner, a
second user with no accounts and anonymous denials. HEAD returns no body.
Only cache policy earns credit.

Strict OpenSpec validation (f1f67c39), formatting (72b246cb), native
preflight and 11 mapping tests (855bc98f) passed. The separate coverage
audit (74b527ec) still lists 3,786 pending requirements. Nine offline cases
passed (f213b40d, matrix-batch-6e9xhqj0), including both private exclusions
and the disabled manual write after consent. Five reviewed files matched
the snapshot (2ae4889d).

Inventory, reviews and matrix regeneration and verification passed (23b474aa).
All 754 public mappings and both private exclusions remain intact,
with 100 of 1,304 squares green.

### Protect calendar list responses

Six isolated TypeScript GET and HEAD requests omitted Cache-Control
(fb8d2c16). Rust sends private, no-store for the owner, a user without
accounts and anonymous clients. The binary also rejects another user's
explicit account ID without disclosing the calendar. Only cache policy
earns new credit.

Strict OpenSpec (ea64e8d4), stable rustfmt (53aa11be) and 11 mapping
tests (4cb5e9f1) passed. Nightly rustfmt was unavailable. Native preflight
passed before a subsequent text search missed an escaped label (cc79adbc).
Separate coverage validation left 3,786 requirements pending (f7c29ace).

Ten offline cases passed (c49b482f, matrix-batch-lxth5gt8), including
both private exclusions and disabled manual writes after consent. The
additional case covered a changed tools_mount.rs. TypeScript rejected
a blank root before calling status (7a67c4f3). Rust used the session
folder and rejected an out-of-scope query. All eight floor plan and five
calendar inputs matched the frozen build (b2f69103).

Inventory, reviews, regeneration and matrix verification passed (d92bbf62).
All 754 public mappings and both private exclusions remain intact,
with 101 of 1,304 squares green.

### Protect calendar event reads and preserve paired read refusals

The isolated TypeScript callback omitted Cache-Control on six GET and HEAD
requests (999c7f16). Rust sends private, no-store for event lists, invalid
ranges, missing accounts and anonymous denials. Only cache policy earns
new credit. Strict OpenSpec validation passed (581b66ac).

The first pairing run missed the account policy message (5bf29ece).
After strict OpenSpec validation (98e5df55), paired chat began returning
the fixed refusal when the source check blocks delivery (3535a394).
A subsequent socket wait timed out (f45111a5). The fixture now issues
fresh call IDs and checks reply identity and authorized device delivery
without extending the timeout (6b0ed981, 49d72a75). The timeout cause
remains unconfirmed.

Formatting, native preflight and 11 mapping tests passed (49d72a75).
Separate coverage validation left 3,786 requirements pending (bd3d754f).
All 12 offline cases passed (68284dd7, matrix-batch-vsc3ctb4), including
both private exclusions and disabled manual writes after consent.
The stop, title and worker comparisons used fresh references (c2954c22,
bd9a453f). Reviewed inputs matched the frozen build (b07a2dde).

Inventory, reviews, regeneration and matrix verification passed (94e42dc7).
All 754 public mappings and both private exclusions remain intact,
with 102 of 1,304 squares green.

### Cycle 573. Keep calendar configuration responses private

Rust sends `private, no-store` for calendar configuration reads and
anonymous refusals. The isolated TypeScript callback omitted cache controls
on all six requests (cd4ea669). The binary checks cover provider isolation,
the callback URI, anonymous refusal and empty HEAD bodies.

Strict OpenSpec validation passed (2fd89377), followed by formatting,
native preflight and 11 mapping tests (b623df79). Separate coverage
validation left 3,786 requirements pending (d090a451). All nine offline
cases passed (3bb2a4da, matrix-batch-ricey9w_), including disabled manual
writes after consent. Five reviewed files matched the frozen build
(cab4d04c). Inventory, reviews, regeneration and matrix checks passed
(a17858ca) with 103 of 1,304 green, 754 public mappings and two private
exclusions.

### Cycle 574. Keep Google Calendar authorization links private

Rust sends `private, no-store` on Google connection responses, including
anonymous and unconfigured requests. Six isolated TypeScript requests
omitted Cache-Control (03471a0f). Binary checks cover fresh authorization
state, the challenge, refusals and empty HEAD bodies.

Strict OpenSpec validation passed (411ed5c8, cc8f527b). Concurrent worker
edits invalidated the first run (0e3c4edb). The rebuild exposed an unhandled
SourcePolicy error (bba73959). I retained the concurrent adapter fix and
added a regression for both masked source denials. Formatting, native
preflight and 11 mapping tests passed (ef3cb5d7, 55c74d7c). Separate
coverage validation still lists 3,786 pending requirements (40271ae1).

Three paired tests and 11 offline binary cases passed (d167ddc5,
matrix-batch-agccmnul), including disabled manual writes after consent.
Five calendar and ten worker files matched the frozen build (52e314a7).
The worker comparison (c64ec147) retained the socket exclusion. Inventory,
review and matrix checks passed (d6439cdc) with 104 of 1,304 green,
754 public mappings and two private exclusions.

### Cycle 575. Prevent caching calendar callback responses

Rust sends `private, no-store` on calendar authorization callbacks.
The isolated TypeScript handler omitted Cache-Control on six GET and HEAD
failures (f24adae3). The Rust binary checked missing codes, escaped provider
errors, unknown state, disallowed origins and empty HEAD bodies. No real
provider exchange was tested.

Strict OpenSpec validation (f622bd29), formatting (a72944d3), native
preflight, 13 mapping and callback tests and nine offline binary cases
passed (49f6a255, matrix-batch-6x9s2y9q). The manual write remained
unavailable after consent. Separate coverage validation left 3,786
requirements pending (8252ecf1). Five reviewed files matched the frozen
build (69bda6b0). Inventory, reviews, regeneration and matrix checks
passed (2448f008) with 105 of 1,304 green, 754 public mappings and two
private exclusions.

### Cycle 576. Keep email account reads private

GET and HEAD account lists and anonymous refusals now carry
`Cache-Control: private, no-store`. The isolated TypeScript handler
omitted the header on all six requests (1c77be82). Only cache protection
earns credit. HEAD with invalid setup data stays on the read path and
returns an empty body. POST still rejects that data.

Strict OpenSpec validation (ad1a14ac), formatting (42211501) and 13
mapping and route tests passed (aa8d3e42). Concurrent filesystem watch
changes invalidated the first expanded run (ca1fc353). All 13 offline
cases then passed on unchanged inputs (11f4e163, matrix-batch-klev2rcc),
including restricted file delivery, the private worker exclusion and
disabled manual writes after consent. All 37 reviewed files matched the
build (eb2f9c2b). Native preflight passed and the separate coverage audit
left 3,786 requirements pending (b9f66e74). Inventory, review, regeneration
and matrix checks passed (29bed727) with 106 of 1,304 green, 754 public
mappings and two private exclusions.

### Cycle 577. Keep email provider settings private

GET and HEAD requests for email configuration now receive
`Cache-Control: private, no-store`, including anonymous refusals.
Only the configured owner saw Gmail enabled. HEAD returned no body.
The isolated TypeScript handler omitted the header on all six requests
(89bea16b). Only cache protection earns credit.

Strict OpenSpec validation (77b30b0f), formatting (1bb70a60), native
preflight, 13 mapping and route tests and nine offline binary cases
passed (731de1b5, matrix-batch-uijlsgq4). All 20 reviewed files matched
the build (0e4871c6). The separate coverage audit left 3,786 requirements
pending (d136e958). Inventory, reviews, regeneration and matrix checks
passed (4eb79258) with 107 of 1,304 green, 754 public mappings and two
private exclusions.

### Cycle 578. Keep email authorization links private

Email connection GET and HEAD responses now send `Cache-Control: private, no-store`.
The binary checks fresh authorization state, omitted secrets, missing settings,
unknown providers, anonymous requests and empty HEAD bodies. The isolated
TypeScript handler omitted Cache-Control on eight requests with stubbed
authentication and provider calls (e6ef3939). Credit covers caching only.

Strict OpenSpec validation (07a7f616), formatting (1afacc06), native
preflight, 13 mapping and route tests and nine offline binary cases passed
(b3bc56c0, matrix-batch-iui0gk1b). All 20 reviewed files matched the build
(672e5b7b). The separate coverage audit left 3,786 requirements pending
(9db93712). Inventory, reviews, regeneration and matrix checks passed
(669b1b4b) with 108 of 1,304 green, 754 public mappings and two private
exclusions. Manual writes remain disabled.

### Cycle 579. Keep email callback pages private

Rust sends `Cache-Control: private, no-store` on email callback HTML.
The offline TypeScript handler omitted the header on four GET and HEAD
requests for missing codes and denials (950d61bd). Teams kept its plain
text response and exact `no-store` policy. Credit covers HTML caching only.

Strict OpenSpec validation (fd8fcf4b), formatting (45db099f), native
preflight, 13 mapping and route tests and nine offline binary cases passed
(9af05b35, matrix-batch-6v1kwp8z). All 20 reviewed files matched the build
(3b21921e). The separate coverage audit left 3,786 requirements pending
(01103366). Inventory, review freshness, regeneration and matrix checks
passed (bd1e0bfa) with 109 of 1,304 green, 754 public mappings and both
private exclusions. Manual writes remain disabled.

### Cycle 580. Keep email message lists private

GET and HEAD on `/api/email/messages` now send `Cache-Control: private, no-store`.
The isolated TypeScript handler omitted the header in eight offline requests
(60f6922f). Rust kept the owner's cold cache response, rejected another
user and a missing account, required authentication and kept HEAD empty.
The local mailbox fixture also checked a populated inbox and denied access.

Strict OpenSpec validation (d4516b0f), formatting, native preflight, 13
mapping and route tests and nine offline cases passed (41b7c87e). The
first matrix count check failed at 109 (8a250775) because the review
named the ownership test. Adding cache assertions to the mapped mailbox
test and running both tests brought the batch to ten passing cases
(e6d0de37, matrix-batch-oimbgvnt). All six review files matched the build
(6bcb0c39). Inventory, review freshness and matrix checks passed (2fbc17f7)
with 110 of 1,304 green, 754 public mappings and both private exclusions.
The separate coverage audit left 3,786 requirements pending (2097cd39).
Manual writes remain disabled.

### Cycle 581. Keep mailbox folder names private

GET and HEAD on `/api/email/folders` now send `Cache-Control: private, no-store`.
The isolated TypeScript handler omitted this header on eight requests with
synthetic accounts (ee56b9b9). Rust returned INBOX and Trash to the owner
through the local mailbox fixture. Another user and a missing account
received 400, unauthenticated requests received 401 and HEAD bodies stayed
empty. Credit covers only the HTTP cache policy.

Strict OpenSpec validation (590b66d4), formatting (315fd013), native
preflight, 25 mapping and route checks and ten offline binary cases passed
(421cd7d3, matrix-batch-_pgxgkdf). All six reviewed files matched the build
(f96822f7). The separate coverage audit left 3,786 requirements pending
(f9d661f5). Inventory, review freshness, regeneration and matrix checks
passed (fa34f74b) with 111 of 1,304 green, 754 public mappings and both
private exclusions. Manual writes remain disabled.

### Cycle 582. Keep individual email messages private

GET and HEAD on `/api/email/messages/:id` now send `Cache-Control: private, no-store`.
The isolated TypeScript handler omitted this header on eight requests
(3d7f5b98). The Rust mailbox fixture returned the subject and body to the
owner. A second user and a missing account received 400, anonymous requests
received 401 and no refusal exposed the subject or body. HEAD bodies stayed
empty. Credit covers only the HTTP cache policy.

Strict OpenSpec validation (3f6a6bb7), formatting (09062cc7), native
preflight, 25 mapping and route checks and ten offline binary cases passed
(631f818e, matrix-batch-udgnb1ja). Six reviewed files matched the build
(bd9c6dda). The separate coverage audit left 3,786 requirements pending
(a1549600). Inventory, review freshness, regeneration and matrix checks
passed (8df235f0) with 112 of 1,304 green, 754 public mappings and both
private exclusions. Manual writes remain disabled.

## Cycle 583 — Email discovery error privacy

Rust sends `Cache-Control: private, no-store` on email discovery errors.
Six offline TypeScript GET and HEAD responses omitted that header with
synthetic authentication and a failing discovery stub (6fd11109). Rust
preserved the exact 400 errors for missing addresses and owner@localhost,
anonymous 401 responses and empty HEAD bodies. Credit covers only error
cache policy. No provider lookup was needed.

Strict OpenSpec validation (43311e18), formatting (0185e126), native
preflight, 25 route and mapping checks and ten offline binary cases passed
(bb7328d0, matrix-batch-g5kn331n). All 22 reviewed files matched the build
(e239c66d). The separate coverage audit left 3,786 requirements pending
(7e74439d). Inventory, freshness, regeneration and matrix checks passed
(78cae6d1) with 113 of 1,304 green, 754 public mappings and both private
exclusions. Manual writes remain disabled.

### Cycle 584. Keep push device lists private

Rust sends `Cache-Control: private, no-store` on push device lists and
authentication errors. The isolated TypeScript handler omitted that header
on all six GET and HEAD requests (8a9b1f4a). Rust checked owner separation,
token omission, anonymous rejection and empty HEAD bodies. Credit covers
only cache policy.

Strict OpenSpec validation (4ed26c81), formatting (132f4a31), native
preflight, 25 route and mapping checks and 11 offline binary cases passed
(5890c4d4, matrix-batch-b60flkoq). All four reviewed files matched the
build (e863b2d2). The separate coverage audit left 3,786 requirements
pending (c5262594). Inventory, freshness, regeneration and matrix checks
passed (4c92627f) with 114 of 1,304 green, 754 public mappings and both
private exclusions. Manual writes remain disabled.

### Cycle 585. Keep routine lists private

Rust sends `Cache-Control: private, no-store` on routine lists and
authentication errors. The isolated TypeScript handler omitted that header
on all six GET and HEAD requests (c2b3a53f). Rust checked owner separation,
saved times, anonymous rejection and empty HEAD bodies. Credit covers
only cache policy.

Strict OpenSpec validation (3c0810e2), formatting (be302e56), native
preflight, 25 route and mapping checks and 11 offline binary cases passed
(d715a4ba, matrix-batch-g0gbnfwp). All four reviewed files matched the
build (5fe8b831). The separate coverage audit left 3,786 requirements
pending (44c1bc8a). Inventory, freshness, regeneration and matrix checks
passed (766b381c) with 115 of 1,304 green, 754 public mappings and both
private exclusions. Manual writes remain disabled.

### Cycle 586. Keep pending consent lists private

Rust sends `Cache-Control: private, no-store` on pending consent lists
and authentication failures. The isolated TypeScript handler omitted it
on six GET and HEAD responses (740b7126). The binary checked two users
with an empty queue, anonymous rejection and empty HEAD bodies. Only
cache policy earns credit. Approvals and rejections are unchanged.

Strict OpenSpec validation (ee16b604) and formatting passed (51f12422).
The first build failed in private review (4427b312). A fixed error string
preserves the project access check and satisfies the callback type
(202c1680). Native preflight, 25 route and mapping checks and 13 offline
cases passed (6b2d0d22, matrix-batch-7s7che_r). After an owner rename,
Rust stopped the temporary title session immediately. The TypeScript
replay sent another turn first (1fb39c57). All 13 reviewed files matched
the build (f599a59a). The separate coverage audit left 3,786 requirements
pending (19734738). Inventory, freshness and matrix checks passed
(d422f4a9) with 116 of 1,304 green, 754 public mappings and both private
exclusions. Manual writes remain disabled.

### Cycle 587. Keep mobile device lists out of caches

Rust sends `Cache-Control: private, no-store` on mobile device lists and
authentication errors. The isolated TypeScript handler omitted it on four
successful GET and HEAD responses with empty and populated registries
(dba41d7c). The comparison covers cache policy only. The binary checked
the registered phone ID, anonymous rejection and empty HEAD bodies.

Strict OpenSpec validation (29d20086), formatting (d7ad6e90), native
preflight, 25 route and mapping checks and 12 offline binary cases passed
(287c4d24, matrix-batch-6tn7naun). All four reviewed files matched the
build (1d887117). The separate coverage audit left 3,786 requirements
pending (037fecab). Inventory, review freshness and matrix checks passed
(04bd9078) with 117 of 1,304 green, 754 public mappings and both private
exclusions. Manual writes remain disabled.

### Cycle 588. Keep mobile session lists out of caches

Rust sends `Cache-Control: private, no-store` on active mobile session
lists and authentication errors. The isolated TypeScript handler omitted
the header on six GET and HEAD responses (6c32fe66). The binary verified
owner filtering, archived session exclusion, anonymous rejection and
empty HEAD bodies. The comparison covers cache policy only.

Strict OpenSpec validation (5cc47d23) and formatting (9a25ac52) passed.
Native preflight and 25 route and mapping checks passed before the build
was interrupted (128ea78b). The resumed run passed 12 offline binary
cases (2d4b2485, matrix-batch-iioxf4sf). All four reviewed files matched
the build (5408042e). The separate coverage audit left 3,786 requirements
pending (db4a3a5c). Inventory, review freshness and matrix checks passed
(c0111cc1) with 118 of 1,304 green, 754 public mappings and both private
exclusions. Saving external tool connections remains disabled in Rust.

### Cycle 589. Keep mobile discovery addresses out of caches

Rust sends `Cache-Control: private, no-store` on mobile discovery GET
and HEAD responses, including rejected origins. The isolated TypeScript
handler omitted the header on four responses across two synthetic hosts
(38b6249f). The binary checked connection addresses, timestamp format,
origin rejection and empty HEAD bodies. Credit covers cache policy only.

Strict OpenSpec validation (0bab0453) and formatting (2f63c4f9) passed.
Native preflight, 25 route and mapping checks and 13 offline binary cases
passed (7879378c, matrix-batch-pzfngs0o). Five reviewed files matched the
frozen build (ad573c70). The separate coverage audit left 3,786 requirements
pending (f64d706e). Inventory, review freshness and matrix checks passed
(6c09e67e) with 119 of 1,304 green, 754 public mappings and both private
exclusions. Saving external tool connections remains disabled in Rust.

### Cycle 590. Keep agent halt status out of caches

Rust sends `Cache-Control: private, no-store` on GET and HEAD for
`/api/agent-control`, including authentication failures. The binary
checked that only the halted owner saw the halt, that resuming cleared
it and that HEAD returned no body. The isolated TypeScript handler
omitted the header on six responses with synthetic users and state
(f85b393d). Credit covers cache policy only.

Strict OpenSpec validation (04ec32be) and formatting (0f636059) passed.
Native preflight, 25 route and mapping checks and 14 offline binary cases
passed (1e382a21, matrix-batch-t2ijfylp). Four reviewed files matched the
frozen build (3226ef30). The separate coverage audit left 3,786 requirements
pending (dc1267e0). Inventory, review freshness and matrix checks passed
(912f9dad) with 120 of 1,304 green, 754 public mappings and both private
exclusions. Saving external tool connections remains disabled in Rust.

### Cycle 591. Keep individual maintenance runs out of caches

Rust sends `Cache-Control: private, no-store` on GET and HEAD for stored
runs, missing runs and anonymous requests. The binary preserved stored
output for authorized reads, withheld it on denial and returned empty HEAD
bodies. The isolated TypeScript handler omitted the header on all six
responses (6f2be828). Credit covers cache policy only.

Strict OpenSpec validation (263079ce), formatting (36a3de95), native
preflight and 25 route and mapping checks (bfaf945a) passed. A concurrent
prompt registry edit required a fresh reference check (9a5a9249) and a
new build. All 16 offline cases passed (9d29fc2f, matrix-batch-j3nvk1ed).
The three reviews matched the frozen files. Inventory, review freshness
and matrix checks passed (254b37c3) with 121 of 1,304 green, 754 public
mappings and both private exclusions. The separate coverage audit left
3,786 requirements pending (fbf914dc). Saving external tool connections
remains disabled in Rust.

### Cycle 592. Keep maintenance run lists out of caches

Rust sends `Cache-Control: private, no-store` on GET and HEAD for
`/api/maintenance/runs`, including filtered lists, empty results and
authentication failures. The binary checked list filtering, owner access
and empty HEAD bodies. The isolated TypeScript handler omitted the header
on all six responses. Credit covers cache policy only.

Strict OpenSpec validation and focused formatting passed (c54125d8).
Native preflight passed (376436aa), as did all 37 inventory and mapping
checks (94cb25f6). After two build queue timeouts, the frozen retry passed
all 16 offline cases (bf66f962, matrix-batch-i7f0v460), including both
private-event exclusions. The three refreshed reviews and the new list
review matched the tested files and passed the freshness check
(18c147e4). The separate coverage audit passed its inventory checks
(9c9d2639). The strict parity gate found 3,786 pending requirements
(e3d1f5e5). Saving external tool connections remains disabled in Rust.

### Cycle 593. Keep dismissed Floor Plan findings out of caches

Rust sends `Cache-Control: private, no-store` on GET and HEAD for
populated and empty dismissal lists, missing project queries and anonymous
requests. The binary checked response status, authorized bodies and empty
HEAD bodies. The isolated TypeScript handler omitted the header on all
eight responses. Its source and fixture hashes matched the recorded run
(03a98b02). Credit covers cache policy only.

Strict OpenSpec validation (512bbc42), focused formatting (3ac7dd4b),
native preflight (e248ac15), inventory (b517110f) and all 58 mapping tests
(d4f14ca0) passed. The guarded batch passed all 32 cases with unchanged
inputs (42bb69ae, matrix-batch-dd0wkbpb), including both private-event
exclusions and denial of saving external tool connections after owner
consent. The separate coverage audit passed (df64e1f6). Strict migration
parity still has 3,786 pending requirements (6ee2d818).

The regenerated matrix passed its freshness check (13c4f9c7) at 68 of
1,305 green, with 755 public mappings and both private-event exclusions.
The merge changed inputs for 55 earlier comparisons. Their records remain
in the ledger and their green credit requires fresh review.

The Floor Plan export comparison was renewed after exact comparison
with the archived Rust inputs (eba3b293) and the passing export case
(42bb69ae). The intervening route and regression changes affect only
the dismissed-list endpoint. The original offline TypeScript export
fixture and result hashes matched (1416bd51). The renewed export row
preserves the comparison about current Health counts and private reasons.

Two pinned TypeScript runs reproduced the saved-flow, concurrent refresh,
copied-HTML timestamp and nested Next Pages differences (700415cc,
d2f4cdb2). The nested-pages scanner inputs were checked against their
historical hashes before replay. Six comparisons were renewed after
matching the archived Rust inputs and every live input to the passing
binary batch (42bb69ae). This restored four interface rows and two
source rows.


### Reverify the question HTTP ownership comparisons

The offline TypeScript replay (d3b26d3e-3652-4b18-899e-fefb2f0f12c2) listed an unowned request in
both public query forms and accepted cancellation and submission, emitting a
resolution event in each case. The replay input and output checksums are in
`.jait/artifacts/gateway-rust/question-http-replay.MSD3l2/`.

The 32-case frozen Rust run (42bb69ae-f85b-40af-9e38-bff4d6dc6f69) passed the public owner-only
question regression and both private-event exclusions. The reviewed Rust
files match that run, and the sole drift in these four reviews was the
answer normalizer's visibility. The public list, cancellation, submission
and route-source reviews retain their ownership comparison. Native preflight
and the separate coverage audit passed. Strict parity still reports 3,786
pending requirements.

### Reverify the question reconnect snapshot comparison

The isolated TypeScript replay (8aab2e40-080c-4a49-970b-6052c70a97f0)
returned both pending questions on reconnect and still allowed internal
cancellation. It ran with networking disabled against the current
inputs. The input and output checksums are in
`.jait/artifacts/gateway-rust/question-reconnect-replay.cupyci/`.

The frozen Rust binary test (42bb69ae-f85b-40af-9e38-bff4d6dc6f69)
returned only the signed-in user's pending question and preserved the
internal request for service cancellation. All four Rust inputs matched
the tested source. The runtime application and WebSocket module were
the two changed inputs. This renews the Question Service source
comparison.

### Reverify the project activity membership comparisons

The offline TypeScript replay (58ed5ea7-9eaf-411d-ab5c-5588964cd497)
sent two activity events to the owner with a stored membership and one
to the current member. The outsider and revoked member received no
activity. The input and result checksums are in
`.jait/artifacts/gateway-rust/project-activity-replay.lR1iTR/`.

The frozen Rust run (42bb69ae-f85b-40af-9e38-bff4d6dc6f69) delivered
one event each to the owner and member, excluded the outsider, and
stopped delivery after revocation. The runtime application and
WebSocket files changed since the previous reviews. All four Rust
inputs matched the passing binary run, and all three TypeScript inputs
matched the offline replay. This restores the activity recipient
comparison, the public WebSocket event row, and the Project Service
source row.

### Reverify the archived project HTTP listing

The offline TypeScript HTTP replay (d4f5d04e-abbd-41fd-add8-bbad01126393)
returned the archived project to the owner and current member, hid it
from the outsider and returned 401 to the anonymous caller. The input
and result checksums are in
`.jait/artifacts/gateway-rust/archive-http-replay.wckWiF/`.

The frozen Rust run (42bb69ae-f85b-40af-9e38-bff4d6dc6f69) preserved
the owner's archived listing and omitted the archived project from the
member's successful response. The Rust project route file was the
only changed review input. All three Rust inputs matched the passing
binary case and both TypeScript inputs matched the HTTP replay. This
restores the public project list and project route source comparisons.

### Cycle 594. Distinguish chat tool events from socket messages

The web settings guide receives `tool_start` and `tool_result` on the chat
HTTP stream. The reference replay (6af15a28) delivered the pair for the
live session and skipped replay and read-only sharing. The Rust binary
delivered the matching start and result on approval and rejection and
preserved the provider call ID (7083b782, matrix-batch-l2859gqs). All nine
offline cases passed, including both private exclusions and denial of a
manual write after consent.

The inventory keeps all 759 candidate keys in order. It records both
stream mappings without socket broadcast credit. A new sender, changed
consumer or missing test requires review. The session activity reducer's
local actions (`clear`, `reset`, `snapshot`, `start` and `stream`) are
distinct from the subscription and socket traffic. The scanner still
checks identical names in socket handlers and other files.

Strict OpenSpec validation (b2754054), inventory generation and checking
(d9d488b9) and 104 mapping tests (a31e8312) passed. There are 757 public
mappings and two private exclusions. The 123 existing comparison records
are unchanged. The freshness gate flagged 38 of them. The native preflight
passed (a7333c5f). The separate coverage audit (5ac08ad2) and strict check
(5fd94d15) reported a changed Messenger service reference and 3,786 pending
requirements. This transport correction earns no comparative credit.

### Cycle 595. Keep project files out of shared caches

The project router now defaults GET and HEAD replies to `private, no-store`.
It preserves explicit policies, including the download response's exact
`no-store` value. The offline TypeScript handlers omitted a cache policy on
26 of 28 replies across seven paths. The binary regression checks owner
access, signed-out and foreign requests, path rejection and file bytes.

### Cycle 596. Protect the folder picker

The same default covers node lists, roots and browsing, including local
errors and unavailable devices. All 18 reference GET and HEAD replies
omitted a storage policy. The Rust fixture also checks the listing and
empty HEAD bodies. It uses no remote service.

### Cycle 597. Check the stored owner on a fresh database view

A queued TypeScript add saved a synthetic manual after a second connection
changed the owner. Its next request was denied. The Rust regression first
reproduced the stale read. The staging guard now rejects an existing
transaction or unfinished read cursor and checks gateway ownership, the
active chat and execution location in one fresh view. It runs before
consent and again under the document lock. It leaves the caller's
transaction alone.

The warm runner passed 15 tests (90a5fdb2), including cancellation and
one-time approval. The candidate check never publishes a file. Manual
writes remain disabled. The offline reference used a disposable database
and a fake discovery adapter.

### Cycle 598. Reject ambiguous Teams sign-in requests

The Rust handler checks the original JSON bytes before selecting a sign-in
flow. It rejects repeated timestamps and reference IDs, including an escaped
duplicate key. The reference handler reached the fake sign-in adapter for
all three duplicates. The replay exercised 32 inputs. Both 22-case Rust
runs (285447d4 and 9f6a69f9) passed their individual tests but failed the
final integrity check after source changes. Neither run supports credit.

### Cycle 599. Keep initial terminal frames in order

The reference sends the subscription receipt, buffered output if present,
then the exit of a closed terminal. Unauthorized callers read no buffer.
Rust now keeps those frames together before announcing size control.
The new case checks an empty window, resubscription and shell exit. The
first combined run (959d78a7) timed out in queue admission before testing.

### Cycle 600. Restore the offline plugin runtime

The reference plugin's setup marker appeared only after enablement. The
isolated Rust lifecycle case clears its search path. The runner now mounts
a checked, read-only launcher for the existing container Node executable
only in this case. All 32 runner and eight review tests passed (38ff4f09).
The original lifecycle assertions and network isolation remain in force.

### Cycle 601. Retain the Network contracts after a client change

The client stopped calling its old node health probe. The inventory now
rejects its return without review and still requires the scan, topology
and deployment routes. All 114 mapping tests passed (9b5d341d). The
matrix check (1f0c7012) retained 757 public mappings, both exact private
exclusions and 123 frozen reviews.

### Cycle 602. Bound provider sign-in waits

A cold provider list now shares one wait budget across its sign-in checks.
A caller can stop waiting without cancelling the underlying lookup. An
unanswered check leaves the sign-in state unknown. Two simultaneous
reference list requests both waited for the held agent, including during
startup warm-up. A third read used the completed snapshot (37dac7b4).
The native fixture holds the agent until both lists return.

### Cycle 603. Reserve another user's private provider ID

The isolated reference accepted a paired device's claim to another user's
private provider ID for an agent profile, a new thread and a thread edit.
The new native fixture checks those three writes, normal capabilities,
another user, revocation and the stored rows. The paired fallback needs
a passing owner-boundary regression before any comparison is credited.

### Cycle 604. Count machine enrollment separately from listing

The offline client sent eight requests across three distinct method and
path pairs (9927bdee). Choosing the first Rust method omitted enrollment
on the listing path. The focused regression failed on the missing POST
(bd410e8d), then passed after adding both methods and the action endpoint
(1e144351). The wider check exposed the obsolete client list and three
missing binary evidence checks (d6658b6d). The exact list now requires
all three additions and every previous entry (8073a521). The isolated
fixture uses a disabled local entry and no commands or credentials.

The generated matrix and its check (2c0a1d70) retained the original 1,307
cells in order. All 757 earlier public mappings and both private exclusions
remain. The three machine contracts await binary evidence. The review
gate (3ca4fb4f) found 53 stale records, including 15 previously shown in
green. The 123 frozen reviews are byte-for-byte unchanged. The live page
shows 70 of 1,310 green. The count alone cannot identify regressions.

### Verification checkpoint for cycles 595–604

Strict OpenSpec validation passed for all ten changes (03b7898a). The
eight separate offline replays matched their saved output byte for byte
(1aa2662f). Native preflight passed all 545 sources (d29ae750). Contract
coverage (a1a45e3a) and strict parity (ef77299a) failed on the Messenger
service fingerprint with 3,786 requirements pending. Both protected ledgers
retain their starting hashes. No cutover or readiness claim follows.

The first two replacement captures stopped on concurrent source changes.
The next capture passed isolation, then rejected an out-of-range queue
wait before compilation. The 33-case run uses that same captured source
with normal queue admission. Its final report is required for credit.

That run (e197ec89) reached the queue deadline before any tests ran.
The first warm check (5b190f34) found two obsolete machine calls. Another
edit had already updated them. The next check compiled (f86b2768), but
the machine store and tests changed before its final integrity check.
Neither run verifies the current tree.

### Cycle 605. Reject ambiguous manual addresses before consent

The offline TypeScript handler (9b6633e1) saved four addresses that the
URL parser changed. They contained a literal space, a backslash, a
nonbreaking space or a line separator. The ordinary address and the one
with an encoded space stayed intact. The fixture used fake discovery.

Rust now rejects raw whitespace, control and format characters and
backslashes before it prepares a manual for approval. The new regression
checks that rejection emits no approval notification. It also checks
that each accepted address stays identical through a single owner
approval and the locked candidate check. Public writes remain disabled.
The earlier 15 owner tests passed on the previous revision (90a5fdb2).
The expanded Rust run and isolated writer check are pending.

Native preflight passed all 545 sources (a2d705bc). Contract coverage
(55d90bcd) and strict parity (0ca32496) still report a changed Messenger
source and 3,786 pending requirements. The inventory check retained all
757 prior public mappings and both private exclusions. Three of the
116 mapping checks failed on the three machine routes (fa1dbd17).
No comparison credit was added.

### Cycle 606. Keep plugin details and configuration private

The isolated TypeScript routes (4b4b1e65) returned 24 replies without a
cache policy across the list, individual records, configuration, missing
IDs and login denials. Rust now applies the private read policy to GET
and HEAD. A HEAD lookup of an ID or configuration uses the read branch.
The new fixture checks that a lookup of the ID `scan` cannot discover a
second manifest. The explicit scan and configuration update remain
separate operations.

The earlier isolated run (af99efb7) also reproduced the paired account
failure from cycle 603. All three requests accepted another user's private
provider ID. The fallback now checks the registry for hidden accounts
after loading the caller's device registrations. The expanded batch
includes both the positive device case and refusal after revocation.

The prior library command (8331e497) left no test result when its
processes ended. Its last log entry was a queue wait. The next batch
uses the registry module so the scheduled ownership tests are included.
No comparison or mapping is awarded for the pending checks.

### Cycle 607. Separate old worker approvals from live chat decisions

The offline thread and profile handlers (ebed7e25) kept the worker
running with either a matching or an unrelated response in the activity
history. An active approval in a separate chat changed the agent's
displayed status to waiting. The worker stayed running. This agrees with
the chat-only approval rule and the current Rust action specification.

The retained profile aggregation test in `binary_boot_services.rs`
expects waiting for the historical event. The older live-view case in
`binary_coverage_100_batch3.rs` expects a raw port, while the managed
viewer uses an owner-bound handle outside the port range. The Messenger
case in `binary_coverage_100_batch4.rs` expects a placeholder recovery
key to restore history without a complete backup. These requirements
remain visible. No assertion, ownership check or recovery check was
weakened. This investigation earns no comparative credit.

The preceding matrix regeneration and check (b27abba4) retained all
1,310 cells and 123 frozen reviews, with both private events excluded
from public delivery.

### Cycle 608. Keep machine header requests read-only

The typed client replay (51c66167) used GET for listing and POST for
saving and the six actions. Cancellation reached both list and frame
requests. The client never decoded either simulated password failure.
There is no matching machine handler in the retired gateway.

The Rust router previously sent HEAD to the same handler as GET, which
only recognized GET before proceeding to enrollment parsing. The new
read handler receives only headers and lists the authenticated owner's
machines. Only POST reaches the writer. The isolated fixture tries valid
create, update and removal bodies with HEAD, checks the saved state and
then exercises the original POST operations and denials.

The current comparison inputs matched all 22 proposed advantages
(c872f5c1). The inventory selected 257 cases in 68 suites (e8c5c4c3),
including the two private exclusions. The 41-case run and library batch
must still demonstrate the behavior. Another edit changed machine
recovery after the snapshot (66685c0b). The three machine mappings stay
open until there is passing evidence for the current inputs.

Native preflight matched 545 files (d3c32d01). Coverage (18134389) and
strict parity (34b69e1d) failed on the Messenger fingerprint, with
3,786 requirements pending. Interface capture (39e275b9) detected drift.
The comparison (1b9630e4) found a new machine schema and changed network
types. Two retired callers reject an unknown host status (ad51f184).
Three inventory assertions failed on the missing mappings (f913420b).
The review gate (7b8cf381) found 53 stale records, including the two
private comparisons. Their exclusions remain separate from any credit
for an advantage. The previous matrix check (d0659e85) retained all rows.
Manual writes remain disabled.

### Cycle 609. Keep worker sessions out of manual approvals

A worker can have an active session owned by the gateway owner. The
isolated TypeScript handler accepted both that worker and an ordinary
chat with fake discovery. Rust rejects a worker before it emits a
consent request, even in Full Access. An ordinary owner chat can still
review the same proposal exactly once. The saved file stayed unchanged.

The warm library run (9fd39c3b) passed all 55 selected tests, including
the address checks from cycle 605, cancellation and ownership changes.
The isolated writer check (9889c9b6) confirmed that an approval cannot
enable the public tool. The internal checks earn no write capability
or public comparison credit.

### Cycle 610. Check the stored chat location again under the lock

The offline TypeScript location selector read the last value when
stored metadata repeated a location field. Six fixtures hid an earlier
remote designation this way. Rust now requires unique fields before
asking for approval and after obtaining the document lock. The test
changes the raw stored metadata during the wait. It rejects ambiguous
locations, including escaped duplicates, and accepts a local chat
that reuses a field name in separate objects.

The ownership cases (9fd39c3b) also reject a stale database view held
by a transaction or an open cursor. They leave the caller's cursor and
transaction intact. Cancellation releases the lock and the saved manual
stays unchanged. Manual writes remain disabled.

### Cycle 611. Protect channel setup and pairing details

A request for channel headers now follows the authenticated reader.
Rust marks lists, status, setup guides and denials private, no-store.
The isolated reference handlers sent all 20 GET and HEAD replies
without a cache policy. The Rust fixture checked that reading the setup
guide preserves the pairing link and keeps the credential hidden.

The first complete 46-case replay (e79a72da) passed. The inventory had
since changed with the machine panel, so the final comparison used the
new snapshot (9889c9b6). All five channel cases passed, including
restart, setup, pairing and shutdown. No live connector was used.

### Cycle 612. Read assessment history without starting work

The history handler used to send HEAD to the branch that starts work.
GET and HEAD now read the signed-in operator's history. Only POST can
start an assessment. History, result details and denials prevent storage.
The isolated reference handled 19 reads without a cache policy and
started no work.

The new binary fixture stored a single completed result and no scope.
It checked the owner, a second user and an anonymous reader. HEAD with
a nonexistent scope returned the history status and no body. POST with
the same input failed scope validation. An empty POST kept its original
error. The result data, owner, start time and row counts stayed intact.
The existing action and cancellation controls passed separately in the
same isolated batch.

All 47 cases passed (9889c9b6). The review (9bec887d) checked every
individual log and 96 live inputs against the captured build. Nine
isolated reference replays matched byte for byte (14c425ca). The 29
new comparisons cover project and folder reads, Teams sign-in,
provider status, paired account selections, plugins, channels and
assessment history. The three machine routes have verified test
mappings only. There is no matching retired handler.

The inventory (28727825) now links all 760 public entries and both
private exclusions to 266 exact tests. It retains all 257 earlier
cases. The mapping and tooling checks passed all 134 tests (7fc2dd42).
The review check (7dfb5949) still flags 53 of the 123 frozen reviews,
including both private comparisons. All 29 additions matched their
recorded inputs (1babc903). The private events earn no broadcast credit.

Native preflight passed all 545 paths (ac4955a4). Coverage (6b87cf34)
and strict parity (acdbf4d8) failed on the Messenger service fingerprint,
with 3,786 requirements pending. Interface capture (2a237296) found
drift. The comparison (fcf4fe45) found a new machine schema file and
two changed network schemas. The migration type check (877cd715)
still found two retired network callers that cannot represent an
unknown host status. Both protected ledgers remain unchanged. These
checks do not establish replacement readiness.

### Cycle 613. Keep skill detail requests on the read path

A signed-in HEAD request for a skill reached a panic and closed its
connection (cebe9c98). It now uses the same lookup as GET. Search,
detail and package reads prevent storage, including sign-in errors and
a missing catalog item. Reading the headers cannot start an install.

The isolated catalog recorded exactly the expected GET requests,
including a detail HEAD carrying a version. Anonymous requests made
no lookups and all local files stayed intact. The original store
installation and removal case also passed (ad8fba4e). The offline
TypeScript handlers omitted cache controls on all 17 matching responses
(c0655c8f). The comparison credits the cache policy only.

### Cycle 614. Separate pull request headers from edits

The detail handler selected the write service for HEAD and returned
a missing-edit error (cebe9c98). GET and HEAD now select the read
service for lists, details and diffs. Only PATCH can edit a pull request.
The private response policy also covers login and ownership errors.

The isolated fake command recorded the same read arguments for GET
and HEAD. A detail HEAD with a new title, body and closed state only
read the pull request. Denied callers ran no command. The existing
approval, rejection and explicit edit checks passed (ad8fba4e).
The reference handlers made seven reads and no edits but omitted
the cache policy from all 19 replies (c0655c8f).

### Cycle 615. Give persona fixtures an explicit provider

The full offline run (193f9103) passed 260 of 266 cases. The UTCP
sign-up timeout cleared on the unchanged capture (b8c156f4).
Two profile saves failed because the disposable gateway had no
connected Codex account. The reference saved only with the provider
registered (43f9c01d). Only the two positive cases now register an
inert provider. The negative control checks that an unconfigured
gateway refuses the same selection and stores no profile. This
fixture repair earns no comparative credit.

All 17 focused cases passed (ad8fba4e), including the private account
boundary, the unmounted manual writer and both private-event exclusions.
The review checked each result and 1,082 live files against the frozen
build (c0f1770e). The three remaining conflicts involve historical
worker approvals, raw live-view ports and an incomplete Messenger backup.
Their original assertions and the current safeguards remain in place.

Native preflight matched 545 paths (caecb3da). The separate coverage
audit (a38057d6) still rejects the Messenger service fingerprint and
reports 3,786 pending requirements. Both protected ledgers and all
previous comparisons remain unchanged.

### Cycle 616. Reject manual identifiers that would lose their suffix

The retired tool stored three different names under one 64-character
identifier. Both longer names replaced the earlier entry for the same
owner in a disposable file with a fake connector (315f3696). The new
Rust test first failed because staging requested approval for the longer
identifier (27e483bc).

Rust now rejects identifiers over 64 bytes before opening the manual
file or requesting consent. Eligible identifiers are ASCII. Both longer
proposals produced no event, left no pending request and preserved the
file. Only the original owner could approve the exact 64-character
replacement, once. The preview and locked candidate matched. All 78
focused checks passed, including cancellation and fresh ownership
checks under the document lock (47786194).

All seven offline cases passed (b5df3754). The public writer stayed
unmounted after approval. Both private events remained excluded.
The review matched 1,265 live files to the capture (db51c1e2).
Staging earns no public writing credit.

Inventory retained 760 public mappings and two private exclusions
across 267 cases (d2c4bda5). Native preflight passed all 545 paths
(9ecb32ad). The separate coverage check failed on the protected
Messenger service record with 3,786 requirements pending (3b9f4785).
The review check flagged 56 frozen comparisons, including both
private events (d1e1cae0). All 37 later reviews matched their inputs.

### Cycle 617. Reject repeated Messenger recovery keys

The retired route passed four repeated fields to a fake restore service.
The real decoder accepted the final value in three cases (9a0e11af).
Before the fix, the Rust handler returned an error but still requested
backup metadata. The request counter caught that side effect (bef01020).

The authenticated handler now checks the original field names before
selecting a key. Literal, escaped, identical and reversed duplicates
made no backup requests. The old placeholder failed before any lookup.
The old incomplete version failed before download. A complete synthetic
backup restored one message and left an unrelated message unreadable.
The ciphertext appeared only in the initial sync (72a248aa).

The same case failed later during a leave and rejoin. The delayed sync
held the command lock needed to leave. The original membership and
notification assertions remain in place. Recovery gets no credit while
its mapped case fails.

The ten other controls passed (6efa2f4e), including the unmounted manual
writer and both private exclusions. Both reference replays matched
(457a2ab7). The review checked 1,268 live files and the Teams passkey
comparison against all 32 reference requests (6ee5edf9). The review
gate still flags 56 frozen entries (ca97e68a).

The inventory kept all 762 rows (efd8b2c5). Preflight passed all 545
paths (8b9a17f5). Contract coverage and strict parity failed on the
Messenger service record with 3,786 requirements pending (81c65027,
523ef608). Interface capture failed (902ca2e8). One machine schema
was added and four files changed (b06d9f64). The migration type
check found two retired network callers that cannot represent an
unknown host status (f210e8ff). Protected ledgers remain unchanged.

### Cycle 618. Let the owner leave during a delayed Messenger sync

In the disconnected replay, the retired connection showed a departed
room as joined after an old reply arrived. Replaying the HTTP command
and service together gave the same result. Both ignored a callback
from a replaced connection (31bc1c8e, c8f928ae).

Before the change, leave failed to finish in five seconds (8750046e).
The background GET now releases the command lock while it waits. Under
that lock the gateway checks the connection, membership and applied
sync count again before opening the device store. A stale response
cannot advance the saved position. The warm run passed 128 tests and
skipped one manual comparison (cad9c4c5).

The binary passed leave, blocked notification artwork, rejoin and
connection replacement. A later send held the lock while the test
waited for a redaction (b68c2edc). The new caller location identified
the wait at line 2506 without extending its deadline (bce0c497).
No new green credit while that case fails.

Ten other cases passed on the same captured build (c2430d49).
Both private exclusions and the unmounted manual writer stayed intact.
Four replays matched and 1,269 checked files agreed (5be60bc3).
Only the Teams passkey comparison was refreshed (4ea59a3e).
The review gate still reports 56 frozen entries (17610a96).

Inventory retained 760 public mappings and two private exclusions
(ad143e33). Native preflight passed all 545 paths (ac6eb0f0).
Coverage and strict parity failed on the changed Messenger service
record with 3,786 requirements pending (c99f610a, 65a98dc5).
Interface capture still differs by one addition and four changes
(a4740e35, 7c0d582b). Two retired network callers reject a nullable
host status (5a0cea70). Protected records were left unchanged.

### Cycle 619. Process redactions while a Messenger send is pending

The old binary could not apply a redaction until the homeserver
acknowledged the send (bce0c497). The disconnected TypeScript replay
retained a late edit in its internal event cache when either the edit
or its target had been removed (ab9c50b1). This check measured stored
events, not whether a client displayed them.

An outgoing text send or edit now keeps its place in the owner queue
and releases the shared state lock during the HTTP exchange. Sync can
record a redaction. Before caching a confirmation, the gateway checks
the session, membership, room encryption, event ID and edit target.
The sender still receives confirmation of delivery. The warm run
passed 130 tests including queue order, cancellation and ownership.
One manual comparison stayed skipped (365e0572).

The binary applied the redaction before acknowledging the send. It
also kept both removed edits out of the conversation and passed the
unread checks. It then attempted an encrypted media upload before
confirming membership (794ed914). The fixture expected zero uploads.
All original checks remain. No new credit.

Ten other cases passed on the same captured build (c5fb275a).
Five replays matched (281cecd9). Both exclusions, the unmounted
manual writer and 1,269 live inputs checked out (2c240ecd). Only
the Teams comparison was refreshed (8e8fe6ce). The review gate
still flags 56 frozen entries (48d1a9f5).

The inventory kept 760 public mappings and two private exclusions
(2b40700f). Preflight passed all 545 paths (d77e3e9f). Coverage and
strict parity failed on the changed Messenger service with 3,786
pending requirements (7df938e4, dc5448fb). The interface checks
found one addition and four changes (2bf03703, d98a2a14, 63ef2fe9).
Two migration type errors remain in retired network callers
(019617f9). Protected records are unchanged.

### Cycle 620. Confirm room membership before uploading encrypted media

The retired Messenger command uploaded encrypted bytes before the
simulated send reported a membership error. Rust now confirms the
sender is still in the room before upload, checks the local session
again and fetches fresh membership before sharing a room key.
The warm run passed 131 tests with one manual comparison skipped
(24a1d6c1). The seven failure cases counted uploads and key requests.
The encrypted round trip and single key share still passed.

The isolated test reached restart and expected a grant from a session
it had signed out of (7e3f05fc). Both gateways clear access on sign-out.
The test now checks that access stays off after a delayed sync and a
different user's request, then obtains the replacement owner's grant.
All 4,315 previous lines remain in order. All eleven cases passed
(1f5e7f90), including both private exclusions and the disabled manual
writer. No production permission changed.

Six offline reference replays matched (f8048e6b). Review compared 2,434
live and captured files (38b55f7f). It confirmed three advantages for
the recovery route, attachment command and background connection.
Four repeated recovery keys caused no backup requests, a failed
membership check caused no upload, and a late sync could not restore a
departed room. The Teams comparison was checked again (c92bd249).
The review gate still flags 56 protected comparisons (a4c8930b).

Inventory retained 760 public mappings and two private exclusions
(701bc403). Native preflight passed all 545 paths (789fba6f).
Contract coverage failed on the changed Messenger service (37f98009).
Strict parity still has 3,786 pending requirements (3be85b5a).
Interface capture failed on one new and four changed files (247331e0,
11f8981f). Two retired network callers reject an unknown host status
(85aa55fb). Protected records and deployment remain unchanged.

### Cycle 621. Preserve unfamiliar settings on a saved UTCP manual

The retired add tool replaced the target and lost four settings in
the disconnected replay (1d2fdf7b). An entry for another owner kept
its extra fields. Before the fix, Rust requested consent for a
replacement that could discard a setting (7e606c67).

The staging code now checks only the matching record against the nine
fields in the saved manual schema. This check runs before consent and
again under the document lock. An unknown setting, even with a null
value or empty name, prevents replacement. A known record may carry
an old approval, but that approval never enters the new proposal.

The warm run passed 132 tests, including no pending request or event,
changes during a lock wait, cancellation, a fresh owner read and an
unchanged file (e79cc9b3). The existing manual Teams comparison was
skipped. All seven isolated cases passed (ab33acae). A different user
could not approve and a second decision failed. The writer stayed
unmounted even after the owner's approval. Both private events stayed
off the socket. Review matched 1,359 live and captured inputs
(aca88f0a). No public write or green credit was added.

Inventory retained 760 public mappings and both private exclusions
(91a7aa50). Native preflight passed all 545 paths (171dbade).
Contract coverage and strict parity failed on the changed Messenger
source with 3,786 requirements pending (51374045, 93f396e8).
Interface capture found one new and four changed files (ee2f1258,
71b311db). Two retired network callers still reject a nullable host
status (fffc5982). Protected files and deployment are unchanged.

### Cycle 622. Keep repository privacy checks in the interface inventory

Six GET mappings now require their dedicated storage checks alongside
the old lifecycle cases. The only inventory changes were those six
additions. All 760 public mappings and both private exclusions remain,
with 270 distinct cases (2c7bf630). All 99 tooling tests passed
(d97358d5).

The disconnected replay used six TypeScript handlers and both request
hooks with in-memory records. Its 42 GET and HEAD replies had no cache
directive (7ce43d51). Rust sent `no-store` on repository lists and
strategies, plan lists and details, todos and proposals, including
denials. The other account saw an empty repository list. All 14
isolated cases passed (93a7be22), including the original tests,
private-event controls and disabled manual writer. Review matched
1,359 Rust and mapping inputs and checked the reference hashes
(8fad732a). Six interface comparisons qualify. The 56 stale reviews
are all in the protected prefix (4396f0fe, b151be18).

Native preflight passed all 545 paths (6e40d397). Both contract checks
still fail on the changed Messenger service, with 3,786 requirements
pending (22d9ca2b, a4255301). This cycle changed only evidence and
coverage links. No service or deployment changed.

The [all-green counter](../packages/gateway-rust/docs/matrix-green.json) tracks tested advantages. The [mapping counter](../packages/gateway-rust/docs/matrix-progress.json) tracks interface test mappings. Run from the repository root. Regenerate after reviewed changes and use `--check` to detect a stale page. Keep failed gates visible in the log. Follow the [replacement gates](gateway-rust-replacement-board.md#coverage-claim-gate) before claiming coverage.

```sh
node packages/gateway-rust/tooling/api-inventory.mjs --check
node packages/gateway-rust/tooling/matrix.mjs
node packages/gateway-rust/tooling/matrix.mjs --check
bun run test:gateway:rust --preflight
node tests/contract/run.mjs coverage
```
