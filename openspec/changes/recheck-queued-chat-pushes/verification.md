# Queued chat push verification

Strict validation passed in execution `3e1768fc-d545-4437-8e5b-3a8a2e243338` on terminal `term-01a2c09f-a6fb-7d9b-be7d-cab6ebf940ae` before implementation. Formatting and whitespace checks passed in `001afddf-4811-451e-be25-04c18237263c`.

[Chat publication](../../../packages/gateway-rust/src/runtime/chat_completion.rs) uses the saved entry point for replies, failures and loop alerts. The separate [user notification sink](../recheck-persisted-user-pushes/verification.md) now checks the user delivery list. Independent payload callers still require only a current registration. The [send path](../../../packages/gateway-rust/src/services/mobile_push.rs) acquires credentials, then checks the exact device and saved state in a single read transaction on the database worker. The [receipt parser](../../../packages/gateway-rust/src/services/chat_notifications.rs) checks the session and replacement identity and requires a Boolean read flag. The check receives no preview. A read dismissal still requires a matching registration. A failed lookup exits before provider handoff. The transaction ends before request construction. Already submitted requests remain under provider control.

[Transport fixtures](../../../packages/gateway-rust/src/services/mobile_push_tests.rs) hold the credential lock until device selection. They cover replacement, read, wrong owner, missing or malformed state, lookup errors, changed registrations and independent sends. The [payload comparison](../../../tests/contract/tests/gateway_rust_mobile_push.rs) exercises the unchanged public API. Rust execution is pending. No live phone or external provider is used.

Execution `ae960b7b-e20f-4280-afb0-cec652e9ff50` ran both eligibility queries extracted from the Rust implementation in SQLite. They accepted current rows and rejected wrong device, owner, token, session, disabled registration and deleted chat. SQLite selected the token and session ID indexes. This verifies the predicates only. The combined Rust library batch is tracked in execution `76f567d6-5f92-4459-a887-0253e0a02d0a`.

## Source consistency

Execution `76f567d6-5f92-4459-a887-0253e0a02d0a` ran 32 passing library tests. The injected registration, saved receipt, read synchronization and queued attention cases passed. The command exited 1 because the final checksums of `routes/chat.rs` and `services/mobile_push_tests.rs` changed. These observations cannot establish a pass on the combined source. See the [frozen rerun](../recheck-persisted-user-pushes/verification.md#frozen-rerun).

## Current mobile scenarios

Execution `6fa19923-e8c3-4355-bb9b-b3d840a370bd` on terminal `term-01a2c113-4041-7a16-b818-95bfd63f13c5` passed [29 isolated tests](../../../.jait/artifacts/bible-mobile-01a2bd25.log) using the [component runner](../../../.jait/artifacts/bible-mobile-01a2bd25.py) and Bun 1.4.0. All cases used fixture credentials and captured transport. No push was sent outside the fixture.

- Thirteen mobile tests covered owner and token moves, read and replacement races, credential delay, stale delivery failures, attention expiry, independent messages and dismissals. A valid chat produced its expected payload without storing the preview. A changed receipt, missing chat, different owner, failed lookup or changed registration prevented the stale send.
- Three [mobile comparisons](../../../tests/contract/tests/gateway_rust_mobile_push.rs) matched live TypeScript for completion context, agent identity, messenger references, timestamps and omitted metadata. Three [receipt comparisons](../../../tests/contract/tests/gateway_rust_input.rs) checked exact stored rows, owner filtering, preview removal, legacy data, UTF-16 limits and eviction.
- Five attention tests, one delivery ledger test and four reference driver controls also passed.

The runner compiles the complete Rust mobile service, attention, chat notifications and delivery modules with cached core and database crates, the relevant session state and queue operations, and the real bounded TypeScript driver. It excludes unrelated browser state, the session wait host test and the HTTP and socket layers. The normal gateway runner, Thread and mobile binary cases remain separate integration checks.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The library covered live and changed registrations, current receipts, independent pushes and delivery preferences, including the session wait test omitted by the component fixture. This run preceded the saved execution wait change and excludes isolated binaries.
