# Native memory save evidence

Inspections `945f568b-d54f-43ea-9390-8da1b4a1338f`, `31df43d0-216f-4fa7-a6e6-727831a290aa` and `ea01afdb-2ba5-4e39-b184-acd899a9c4da` traced the native tool from registration to storage. The generic adapter discards each write count. The engine can return the constructed record even when SQLite skipped the change. Inspection `a31300ce-6c3b-41a8-8a9f-389be5150977` confirmed the [SQLite reproduction](../../../.jait/artifacts/bible-save-01a2bd25/before.log). Both statements returned normally with zero changes. The existing row retained the original content.

## Preimplementation validation

Execution `56df201e-74e0-478c-977d-39019ad60d69` on `term-01a2c15b-5334-7fd4-99d9-f6d896f98190` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-save-01a2bd25/strict.log) before implementation. Inspections `02234598-9b09-4aaf-acb1-a57934a8703b` and `075efd57-bd5b-4997-be55-9667032eecfb` traced the bound executor and [registry](../../../packages/gateway-rust/src/tools/registry.rs). The registry returns a host error message to the caller and can record it in the audit output. Database error text must be withheld before that boundary.

## Prepared change

Execution `a6121686-eb1c-4095-8aff-72251b97de74` created a [separate two-file patch](../../../.jait/artifacts/bible-save-01a2bd25/memory-save.patch) and checked applicability against the [baseline](../../../.jait/artifacts/bible-save-01a2bd25/baseline.sha256). Inspection `cf11f621-39be-495d-a863-a95ffb696aae` followed the insert and replacement into the verification query. Both use the same transaction. The query checks one direct change, disables shared reads and compares every persisted field, including nullable expiry. A mismatch or storage error propagates before commit. The registry maps the fixed failure message to an unsuccessful result with no data. A prepared patch alone does not establish gateway behavior.

## Reproduction and correction

Execution `d5ac4f70-fb67-4727-81cf-d1c59629ff06` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` first ran the new regression against the original scoped code. The [original result](../../../.jait/artifacts/bible-save-01a2bd25/regression.log) returned a record for a skipped insert. With the correction [all five storage tests passed](../../../.jait/artifacts/bible-save-01a2bd25/fixed.log). The harness compiles the scoped operations against cached gateway services and excludes the mounted registry.

The test reads every field in SQLite before and after each failure. Ignored inserts and replacements, a changed source, a removed expiry and a late failure left the entire prior snapshot unchanged. The late failure disclosed no database detail. A successful retry preserved the executing source, identifier and creation time, recorded the new expiry and left unrelated rows alone. Existing tests checked unauthorized deletion, shared reads, membership loss, expiry and project isolation.

Execution `172dcdff-b438-40c0-bebc-cd3693554352` on `term-01a2c15b-5334-7fd4-99d9-f6d896f98190` checked the patch and baseline digests, applied it and matched both files byte for byte with the prepared versions. Rust formatting and whitespace checks passed. Inspection `8fa60155-3823-4a20-8d21-29ce27fe3da4` confirmed the [worker](../../../packages/gateway-rust/src/runtime/chat_memory.rs) rechecks the active session and binding before constructing the engine. A failed operation exits before commit. The worker returns the saved result only after commit succeeds. The native registry and contract checks remain open.

## Blocked integrated verification

Execution `6f2e63be-43d8-480a-a09f-91c36eedc510` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` timed out at [build admission](../../../.jait/artifacts/bible-save-01a2bd25/matrix.log) after 900 seconds. Inspection `7cfd27f0-0626-4ad0-8d9c-342554ee46e4` found only an input manifest and no matrix report. The changed [Plan Run fixture](../recheck-native-history-callers/verification.md#integration-preparation) stopped [registry](../../../.jait/artifacts/bible-save-01a2bd25/registry.log), [contract](../../../.jait/artifacts/bible-save-01a2bd25/contracts.log) and [mounted](../../../.jait/artifacts/bible-save-01a2bd25/mounted.log) checks before execution. No new scenario passed or failed. Lock inspections `cbb4f844-79ae-4f73-aa77-2285192db1dd` and `4456e5e0-4337-40a8-85f7-e8532e27115b` found the shared queue held by a browser test command and the Cargo target held by a separate fix command. The new focused selection checks its own inputs independently of that fixture.

## Public worker message

Execution `2b21961a-d088-419b-bb59-f960a5fb19b1` confirmed that the worker maps the internal save failure to `database operation failed`. The current registry assertion incorrectly expects the internal string. The [entry removal comparison](../confirm-native-entry-removal/verification.md#storage-comparison-before-integration) includes the correction for the next registry run. The inner operation must still return its fixed save error.

## Mounted scoped writes

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The mounted store and registry checks passed persisted-row verification, rollback, private and shared source separation, denied foreign IDs and a session project change during approval. The Rust memory and memory-tool contracts are tracked separately.

## Memory tool contract

The [Rust memory tool contract](../../../.jait/artifacts/contract-parallel/run-ybfHhu/0-gateway_rust_memory_tools.log) passed all 11 cases. It covered save source and expiration, owner-scoped reminders and failed service calls that produce no later effects. The mounted registry and scoped storage checks above verified persisted-row equality and rollback for native chat.
