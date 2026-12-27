# Jait gateway migration matrix

**747 of 749 interfaces have mapped Rust tests.** 2 remain open.

**All-green goal · 1/1289 squares.** Each green square requires a completed, tested advantage over TypeScript. Source files, interfaces and comparisons overlap.

**317 of 538 live TypeScript files (58.92%) have a verified ledger entry and an unchanged fingerprint.** The ledger covers 523 files and marks 369 verified. Review 52 changed references before counting them again.

Test mappings and source reviews measure different things. Neither proves tests pass, measures lines translated or establishes readiness to switch gateways.

## Interface coverage

| Surface | TS entries | Test mapped | Reference only | Missing or incomplete | Mapped % |
|---|---:|---:|---:|---:|---:|
| HTTP | 545 | 545 | 0 | 0 | 100.00 |
| WebSocket | 163 | 162 | 0 | 1 | 99.39 |
| Services | 41 | 40 | 0 | 1 | 97.56 |
| **Total** | 749 | 747 | 0 | 2 | 99.73 |

Each [inventory entry](../packages/gateway-rust/docs/api-inventory.md) has equal weight. WebSocket candidates are included. Rust-only scanner hits receive no credit.

## Open interfaces

| Surface | Contract | Next check |
|---|---|---|
| server-to-client-candidate | `resource.worker-changed` | Windows desktop IPC triggers node.hello. No TypeScript gateway broadcast found. Review the event boundary. |
| Service | `utcpConfiguredConnections` | Verify startup discovery for enabled manuals, owner vault access and tool approval before registration. |

## Source coverage

Live TypeScript files grouped by directory. “Verified” is a [ledger label](../packages/gateway-rust/native-coverage.json) with an unchanged TS fingerprint. Changed entries need fresh review. Unmapped files lack a ledger row.

| Area | Live | Verified | Changed | Implemented | Partial | Absent | Unmapped |
|---|---:|---:|---:|---:|---:|---:|---:|
| Top level | 12 | 4 | 2 | 0 | 4 | 2 | 0 |
| bin | 11 | 1 | 0 | 0 | 5 | 1 | 4 |
| channels | 6 | 5 | 0 | 0 | 1 | 0 | 0 |
| clawhub | 1 | 1 | 0 | 0 | 0 | 0 | 0 |
| cli | 1 | 1 | 0 | 0 | 0 | 0 | 0 |
| db | 6 | 4 | 1 | 0 | 1 | 0 | 0 |
| evaluation | 3 | 3 | 0 | 0 | 0 | 0 | 0 |
| lib | 12 | 11 | 0 | 0 | 1 | 0 | 0 |
| meetings | 7 | 3 | 3 | 0 | 0 | 0 | 1 |
| memory | 4 | 4 | 0 | 0 | 0 | 0 | 0 |
| os-control | 5 | 4 | 0 | 0 | 1 | 0 | 0 |
| plugins | 4 | 4 | 0 | 0 | 0 | 0 | 0 |
| providers | 28 | 17 | 2 | 4 | 4 | 0 | 1 |
| routes | 55 | 37 | 7 | 2 | 7 | 1 | 1 |
| scheduler | 4 | 4 | 0 | 0 | 0 | 0 | 0 |
| scripts | 8 | 3 | 0 | 0 | 3 | 2 | 0 |
| security | 25 | 21 | 2 | 0 | 2 | 0 | 0 |
| services | 159 | 93 | 11 | 2 | 49 | 1 | 3 |
| sessions | 1 | 1 | 0 | 0 | 0 | 0 | 0 |
| skills | 40 | 10 | 3 | 0 | 0 | 27 | 0 |
| surfaces | 15 | 8 | 1 | 0 | 4 | 2 | 0 |
| tools | 125 | 76 | 17 | 0 | 26 | 1 | 5 |
| voice | 2 | 0 | 1 | 0 | 1 | 0 | 0 |
| voice-assistant | 4 | 2 | 2 | 0 | 0 | 0 | 0 |
| **Total** | 538 | 317 | 52 | 8 | 109 | 37 | 15 |

## Where Rust improves on TypeScript

| Behavior | TypeScript | Rust | Evidence |
|---|---|---|---|
| Archived projects | [Listing](../packages/gateway/src/services/projects.ts#L126) accepts membership at the requested status. | [Listing](../packages/gateway-rust/src/services/projects.rs#L327) limits member access to active projects while preserving owner access. This agrees with the active membership rule. | [Archived list assertion](../packages/gateway-rust/tests/binary_project_membership.rs#L704) |
| Activity recipients | [Member IDs](../packages/gateway/src/services/projects.ts#L273) concatenate owner and member IDs. | [SQL UNION](../packages/gateway-rust/src/services/projects.rs#L523) deduplicates overlapping IDs in one query. | Source comparison only. No delivery or speed claim. |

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

The [all-green counter](../packages/gateway-rust/docs/matrix-green.json) tracks tested advantages. The [mapping counter](../packages/gateway-rust/docs/matrix-progress.json) tracks interface test mappings. Run from the repository root. Regenerate after reviewed changes and use `--check` to detect a stale page. Keep failed gates visible in the log. Follow the [replacement gates](gateway-rust-replacement-board.md#coverage-claim-gate) before claiming coverage.

```sh
node packages/gateway-rust/tooling/api-inventory.mjs --check
node packages/gateway-rust/tooling/matrix.mjs
node packages/gateway-rust/tooling/matrix.mjs --check
bun run test:gateway:rust --preflight
node tests/contract/run.mjs coverage
```
