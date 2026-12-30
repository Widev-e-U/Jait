# Reminder target checks

Inspections `b7a3d44b-2f7e-4af0-b90f-e12c166faddd`, `0d572a09-7eef-4986-813a-52c6000584a2`, `50a41c14-413f-41d7-97e2-d6df9f4d56c1` and `1f858a6a-6d63-4f07-a381-f6576afabdea` compared the application mount, authenticated writes, reminder storage, schema, project and session lookup, binary fixtures and reminder HTTP contracts. Creation checks target ownership before the later worker write. Patching limits the row by caller but accepts unverified target IDs. No database owner constraint closes this gap. Existing binary and contract checks cover denied creation, foreign reminder edits and clearing. They do not prove denial of a foreign link on an owned reminder.

## Prepared implementation and controls

Execution `6fcbeda3-60d3-4663-a7e3-22e98413379b` on `term-01a2c14b-1ff1-7fae-8f4d-57dc5b00f36f` passed strict validation before runtime edits. Inspections `439e248b-dd88-4070-863a-57f34303b64d`, `c3f0c17a-d0f7-417d-a89c-fa4397a9c2ae` and `fb0b8c9d-d0e3-4196-a3ef-bdb28136af3c` checked the HTTP owner, native services, auth worker, optional ports and clock. The mounted project list includes accessible projects, whereas the existing creation check uses the project's owner. A shared sidebar entry alone does not permit attachment.

Executions `d5e1141f-c0ee-4b9e-b55a-4318746b7074` and `a2e74579-42b0-44a0-bad6-add6da207524` prepared a [separate patch](../../../.jait/artifacts/bible-reminders-01a2bd25/targets/targets.patch) to keep active verification inputs stable. The native write path checks supplied references and the reminder owner in the transaction. External lookups run outside it. A native project is checked again after any external session lookup. A failed write must roll back even when SQLite reports an error after the row changed. The new tests use an authenticated router, injected services and a fresh database. The binary case compares independent SQL reads, including the timestamp of rejected edits.

After another denied session scenario was added, `56d31c2a-991a-45ba-80e1-0ba3a3eda3b8` verified that the patch applies with whitespace checks. Its SHA-256 is `7d9cb961771bc670326ac457e9ddeb85976cde0c3f67d627ac598a27501f3c16`. Execution `ae1e01eb-a15c-4230-a75c-fccd17007f64` checked the runner scripts and resolved all 28 binary cases. Applying the patch and verifying the integrated paths remain pending.

## Applied native writes

Execution `3b3a6ca1-1556-4e7e-b69d-16b89e5c6ea9` on `term-01a2c150-893a-7845-a992-252cf5a130a4` type-checked the prospective binary test with cached dependencies. It did not start a gateway. Execution `e5c7cbfb-a270-4e36-8703-c9994e680d32` applied the reviewed patch after the earlier batch settled. Execution `495e158c-17b9-472d-aaf1-ce18cf7c97a8` checked patch reversibility, formatting and whitespace.

Inspections `0b52c98c-d12f-4948-b8ce-168ee25e6d2f`, `4924a277-cf50-4180-9768-ec286c5007fa` and `7a12b1ad-fa5e-4abf-b6d5-fa54dfb2cb9c` compared the [mounted write path](../../../packages/gateway-rust/src/routes/reminders/writes.rs), [router tests](../../../packages/gateway-rust/src/routes/reminders/writes/tests.rs), reference handler and storage methods. Native lookups require the exact owner. The former asynchronous sidebar lookup is now separate from native write checks. The injected services run before the transaction. Rechecking the native project after a session callback and the reminder before any native target closes the ownership change window. The route maps omitted fields separately from cleared links. The reference handler performs target checks only at creation, so the new edit rejection is a Rust-specific control.

## Authenticated write scenarios

Execution `cac6fe8c-c757-4fd2-b4e4-535f906ff398` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [156 gateway library tests](../../../.jait/artifacts/bible-reminders-01a2bd25/targets/library.log). All 60 selected inputs matched before and after the run.

All five reminder target cases passed. A changed project owner prevented creation and editing after an external lookup. Losing the reminder returned the reminder error before the session error. A session reassigned to another owner remained inaccessible despite project sharing. Injected lookups respected owner and order. The failed edit rolled back and editing content alone preserved an omitted legacy link. The tests read the stored contents, owners, timestamps and links independently. Binary and differential controls remain outstanding.

## Mounted target controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

All five target checks passed for changed project and session ownership, reminder-first validation, injected denials and rollback. Existing references survived an invalid update. Binary and HTTP contract controls have separate evidence.

## Binary and HTTP target contracts

The [authenticated project case](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/report.json) passed for foreign and missing targets, an edit to owned links and storage state after denied changes. Execution `77dbfec8-bb88-4f61-b986-d44cd01793ab` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed all seven [Rust reminder HTTP contract cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-corrected-contracts.log) with matching selected inputs. The other callback checks preserved owner identity, project-before-session order, response shapes and stored rows.
