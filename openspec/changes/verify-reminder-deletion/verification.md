# Reminder deletion evidence

Inspections `eccb922b-3b3b-4ba9-b1e7-3f5ffc6462e5`, `d06bfbe2-6fd5-41c7-8b42-ea224a07bd7e` and `1ad31b87-6e03-4824-8d25-fd65269efbdc` traced the reference and native services, HTTP failure mapping and binary collision case. The service discards the number of deleted rows. The engine adapter checks that count, but its delete runs as an implicit transaction. The existing binary fixture raises an error before any modification. Execution `9d877564-b59d-4ed9-960d-1eff4b3979b1` reproduced a matching lookup followed by a skipped delete and unchanged data with an in-memory SQLite fixture.

## Rollback and test preparation

Strict validation passed in `c4dea1e1-178b-4b6d-b172-479eb903f573` on `term-01a2c158-adee-776a-bff4-aded7e0d347d` before implementation. In `2368e622-b3c4-4200-9945-dd4edf99d2d9`, a [SQLite experiment](../../../.jait/artifacts/bible-reminders-01a2bd25/deletion/sqlite.log) seeded two rows and raised an error after deleting one. With autocommit the requested row was gone despite the error. Rolling back an explicit transaction preserved both rows. Both table fixtures behaved the same way.

Executions `737ea0ae-1989-4f21-9d51-9c11842610d2` and `6b0c08f6-b311-4b41-85b1-1f7a60f3d79a` prepared a [separate patch](../../../.jait/artifacts/bible-reminders-01a2bd25/deletion/delete.patch). The [request parser](../../../packages/gateway-rust/src/routes/auth.rs) rejects empty JSON bodies, so the authenticated delete fixture sends an empty body with no JSON content type. The router scenarios observe calls to the external port, compare the ordinary rows and read a colliding memory independently. The binary fixture keeps the earlier failure before deletion and adds a failure after mutation for both tables. Execution `463d1417-b55b-4e23-8742-a6803141ec0b` checked whitespace and applicability and prepared the combined runner. Patch application and integrated verification are pending.

## Applied deletion safeguards

The isolated probe `f4a9acb4-558b-4ae6-a555-a37bc2903d15` failed to compile because the harness omitted regex and requested SQLite counts as usize. It ran no scenarios. Execution `4318493f-fa33-4b74-a491-2370f6b3b234` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` verified the preconditions and patch digest, applied the five files and checked [26 expected inputs](../../../.jait/artifacts/bible-reminders-01a2bd25/deletion/inputs.sha256), formatting and whitespace.

Inspection `6f15d7bd-80a7-441f-910d-ed3a5833a3e4` confirmed that [ordinary deletion](../../../packages/gateway-rust/src/services/reminders.rs) checks the authenticated owner at lookup and deletion. A matched zero-row delete is an error. The [route](../../../packages/gateway-rust/src/routes/reminders.rs) commits before invoking an optional memory service on a miss. The [native adapter](../../../packages/gateway-rust/src/routes/reminders/memory.rs) commits only one affected owned, unexpired chat memory. No external callbacks run inside either transaction. These checks cover one requested record. They cannot establish erasure of prior transcripts or backups.

## Standalone deletion results

Execution `61e08880-9944-4680-a2be-bce83ee28ac5` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` checked all five patched files and passed [both storage tests](../../../.jait/artifacts/bible-reminders-01a2bd25/deletion/probe-applied.log). The corrected harness uses signed SQLite counts and includes the missing dependency. Foreign access, ignored deletion and a failure after mutation left both colliding rows intact. A successful retry removed the reminder first. A failed memory deletion preserved the memory until its own retry. Independent counts reached zero only after both successful deletes. The second test checked source ownership changes and expiry isolation.

The combined run `781a3af2-06d7-4be4-842a-7474a071d0fd` detected a source change during copying and stopped before running any gateway scenarios. The storage tests do not establish HTTP behavior.

## Authenticated router results

Execution `ef41741b-924d-4122-81ca-843bf059a073` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [both router tests](../../../.jait/artifacts/bible-reminders-01a2bd25/deletion/router.log). The enclosing command then failed its broader source comparison because the separate Plan Run worker fixture changed. No binary or contract tests ran in that command. Execution `47e4f85d-0965-4e3f-add2-7302dbc91293` verified both named results and matched all 26 scoped file digests against the live tree, frozen copy and manifest before reuse of the build directory.

Inspections `cf11f621-39be-495d-a863-a95ffb696aae` and `8fa60155-3823-4a20-8d21-29ce27fe3da4` checked the [authenticated requests and assertions](../../../packages/gateway-rust/src/routes/reminders/writes/tests.rs). An ignored delete and a failure after mutation both returned a generic error, preserved ordinary rows and made no call to the injected port. Foreign and missing IDs gave the same response. With the native adapter, the reminder disappeared first. A late memory failure left its content independently readable in storage. The next request removed the memory and the repeated request returned missing. The other owner's reminder remained unchanged.

## Mounted deletion controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

Both mounted router controls passed. A matched failure blocked fallback to a colliding memory, and a late memory failure rolled back before a successful retry. Binary and HTTP contract controls have separate evidence.

## Binary and HTTP deletion contracts

The [authenticated deletion case](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/report.json) observed the original reminder and its colliding memory after a failed delete. Retrying removed the reminder first, then the authorized engine entry, and subsequent reads confirmed the result. Foreign IDs used the same missing response. Execution `77dbfec8-bb88-4f61-b986-d44cd01793ab` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed all seven [Rust reminder HTTP contract cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-corrected-contracts.log) with matching selected inputs.
