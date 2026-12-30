# Native single-entry removal evidence

Inspections `54b148ad-b58b-463b-a0f7-46f2be4277e7`, `66a276b6-a169-4d13-8bc5-c9e7cf795c43` and `83e03e20-3a8a-44ea-98f9-d71248bbde50` traced the three deletion sites. They check affected rows without a subsequent existence check. The chat adapter maps the worker error to its display string. Execution `bea75a8b-ea7c-4e6d-af92-f38f318f4b3f` saved [baseline hashes](../../../.jait/artifacts/bible-removal-01a2bd25/baseline.sha256) and [reproduced the SQLite behavior](../../../.jait/artifacts/bible-removal-01a2bd25/before.log) on two synthetic tables. An AFTER DELETE trigger recreated the ID with different content. Both statements reported one deletion with one matching row still present. This tests the storage assumption alone.

## Validation and error handling

Execution `33547c86-54c0-442b-9376-4825cbf0ec87` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-removal-01a2bd25/strict.log) before implementation. Inspections `39cf7838-47bb-4096-9463-51deafe1ccb3` and `d593f0cd-1787-40f0-9a2c-56a25deff298` corrected an initial concern about private error text. The [database worker](../../../packages/gateway-rust/crates/db/src/db/worker.rs) retains the cause internally but already formats operation errors as `database operation failed`. The [registry](../../../packages/gateway-rust/src/tools/registry.rs) receives that string. This is also the expected failure for a changed caller. Preserve the worker behavior and test it through the registry.

## Storage comparison before integration

Executions `9cac1e5e-c374-4fec-ac9a-151727d27264` and `440ff0b8-130d-4060-bc5d-e4cc7fcba0b0` prepared a [six-file patch](../../../.jait/artifacts/bible-removal-01a2bd25/removal.patch) outside the active build. Execution `2b21961a-d088-419b-bb59-f960a5fb19b1` on `term-01a2c15a-bdcb-7b59-b9c2-8a56ccc1f2f2` ran a [comparison](../../../.jait/artifacts/bible-removal-01a2bd25/probe.py) against migrated in-memory databases with cached gateway dependencies. The [original code](../../../.jait/artifacts/bible-removal-01a2bd25/original.log) failed exactly the three restored-ID cases. The [proposed changes](../../../.jait/artifacts/bible-removal-01a2bd25/proposed.log) passed all ten. The probe includes the scoped operations, reminder service, transaction body and native memory port. It excludes HTTP dispatch and registry execution.

Inspection `b68fb4ff-72f7-44b9-95f8-b6e444aadfcc` checked the queries. Both memory paths keep their distinct authorization predicates. A successful count requires a row from a query that only returns one when the ID is absent. A recreated ID under another source or user fails the check. The error leaves the transaction before commit, and the reminder error cannot reach memory fallback. After rollback, direct reads found the original source or owner and original material. Retry succeeded after the failing trigger was removed. The worker test confirmed the public message for two internal causes. The patch also corrects the registry expectation for failed saves without changing worker behavior.

## Applied native checks

Execution `ef034489-6411-4b74-b127-b52719508ef5` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` applied the [combined patch](../../../.jait/artifacts/bible-removal-01a2bd25/integrated/changes.patch) after checking its digest. All seven files matched. Formatting, whitespace and [30 focused inputs](../../../.jait/artifacts/bible-removal-01a2bd25/final.sha256) passed, alongside a comparison of 78 broader paths.

Inspections `302e8c23-cc76-4e19-bca9-084b4dea5c9b` and `448c1c1d-6ed3-4012-ba7b-a4f9f3993134` followed the ordinary lookup, affected row check and absence check to the route's commit. An error exits before the optional callback. Only a genuine miss reaches the callback, after the transaction ends. The native memory callback verifies removal within its own transaction. The [router cases](../../../packages/gateway-rust/src/routes/reminders/writes/tests.rs) compare independent reads, callback arguments and public errors. Inspections `2f5834f1-51a2-4a96-9559-ac04c17d9776` and `a728514e-31dc-4a40-8410-00af43ed679b` also checked that chat search sharing does not extend to forget, and the worker commits before returning a tool result. The generic memory backend and injected callbacks retain their contracts. This evidence covers a selected ID in one table. It cannot certify erasure of copies or derived information.

## Gateway admission

Execution `025c38a9-1ffa-4e00-9c1a-69d85ea6ff79` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` hit the [900-second queue limit](../../../.jait/artifacts/bible-removal-01a2bd25/entry1-library.log) before any library test ran. The [outer check](../../../.jait/artifacts/bible-removal-01a2bd25/entry1.log) also detected a changed module list. Inspections `e62febaf-6028-4a82-b6b8-4dfc3ac98d1c`, `c3cfb016-e301-4550-be6a-b9b7667397c6` and `88725209-c344-4d09-a8c4-5a16daf0f3fe` found lock holder 2636234 followed by 2663570 with four waiters. The sole focused difference added the meeting provider module. Preserve it and refresh the snapshot with the memory source changes. The first check can use the runner's compile-only path while the execution queue is occupied.

## Mounted removal controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The mounted reminder and memory cases rolled back a restored ID or a late failure and allowed a clean retry. A matched reminder failure ended the operation before a colliding memory could be touched. The binary and contract controls have separate evidence.

## Binary and HTTP contracts

The [authenticated engine-memory case](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/report.json) exercised colliding IDs, ignored and failed deletions, private error handling and successful retry. The mounted controls above covered a restored entry under changed provenance and a failed commit. Execution `77dbfec8-bb88-4f61-b986-d44cd01793ab` on terminal `term-01a2c53b-25cb-7295-acd9-2fa9cda3a695` passed all seven [Rust reminder HTTP contract cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/owner-profile-corrected-contracts.log) with matching selected inputs. The memory storage and tool suites also passed.
