# Superseded turn verification

Inspections `085e9925-fb4b-40e1-99df-6e5593939e81`, `7dcb0e40-c4f6-4f0b-9049-4bd1b10000da`, `38ed7d84-e428-4a01-abe2-9a7efc9916ed`, `6f2a726a-5614-46df-ba8e-3d9cfdc17ec1`, `73cc31a4-f67f-41ec-9669-89f155530faf` and `8d357d5e-bf03-4c36-afe6-01a2b7d59994` traced the [ignored test](../../../packages/gateway-rust/tests/chat/conversation.rs), [model history](../../../packages/gateway-rust/src/runtime/chat_store.rs), [full projection and stream tail](../../../packages/gateway-rust/src/runtime/chat_projection.rs) and [checkpoint migration](../../../packages/gateway/src/db/migrations.ts). Message deletion makes the stored projection count stale. Full rebuild and model replay both independently read the journal after the handoff boundary. Neither read checks whether a user accepted an edit. Saved checkpoints have foreign keys to both retained and source prompts. The next controlled tests must distinguish a replay exclusion from actual erasure.

Execution `9e1eda2b-55d8-4f12-9c05-8e4354394c2e` passed [strict OpenSpec validation](../../../.jait/artifacts/bible-replay-01a2bd25/strict.log) before implementation. Inspections `0e8f1c28-6546-4f75-bfec-c34421a2c865`, `73b0d18b-5088-47d1-8f70-9c78ade78aec` and `9ad32984-eb5b-47e2-bc13-7a6b320e666f` checked [the source inputs](../../../.jait/artifacts/bible-replay-01a2bd25/before.sha256), session event key, client ID reservation and native turn lifecycle.

## Reader comparison

Execution `c5dae4f0-6cfa-4f19-ac65-457f6f7b36cd` stopped when the chat route changed. Inspections `808f2a6a-5dd5-4c15-b2d3-cd70589c0719`, `74b2a0a9-c797-4877-8427-7b7c40e97c87`, `05966a1f-2143-4866-b977-52bfd02c4aee` and `86e3f185-643c-4ca6-bc13-7ecb99e85c9b` checked concurrent [Thread session changes](../../../.jait/artifacts/bible-replay-01a2bd25/threads.sha256) against [the original inputs](../../../.jait/artifacts/bible-replay-01a2bd25/original.sha256) and the frozen tree. The route still calls the same edit transaction. Session search gained an additional Thread exclusion and retained the source consistency checks.

Inspection `e11d208d-f244-495d-b679-63f8ff7867aa` checked the proposed event readers. Execution `dc726c82-5b1a-45b2-a01d-406d479ba2e2` exercised [seven extracted queries](../../../.jait/artifacts/bible-replay-01a2bd25/sql.py) against a synthetic in-memory journal. The [comparison](../../../.jait/artifacts/bible-replay-01a2bd25/sql.log) showed that a flood of superseded tool frames previously pushed a retained frame past the 96-frame limit. Filtering before the limit preserved that frame and omitted discarded model messages, rollback markers, terminal receipts and stream content. Unrelated chat events, handoff bounds and newer messages remained intact. The query fixture supplies the edit interval directly and does not test its creation.

## Applied storage and readers

The proposed storage comparison `b631ff02-f900-4a1d-a5ee-6a92ab62fdb5` passed five cases. Before application, `7a1cfc6a-1634-422f-a3fb-f4044cf1d15a` confirmed that concurrent Thread changes left the edit route mounted and that the stream-write refactor left the model history query intact. Execution `dd5ab4e7-f130-425c-bd79-868f20b0ba44` applied the patch after checking its context and recorded [the applied inputs](../../../.jait/artifacts/bible-replay-01a2bd25/resumed-after.sha256).

The [edit transaction](../../../packages/gateway-rust/src/routes/chat_edit.rs) records the cut after the current owner, active session and project checks. [The cut](../../../packages/gateway-rust/src/runtime/chat_edit_history.rs) uses a session key and inclusive event bounds. It verifies the client identifier or generated identifier against the saved user event. A prior import or fork can precede the native boundary. The original journal and client identifier reservations stay in place. Deleted message rows invalidate dependent checkpoints through their existing foreign keys. Projection keeps the original event high-water mark and uses the filtered journal during full rebuild. Both provider history paths apply the same filter before reading saved messages or selecting recent tool frames.

Execution `b2b626cc-0f5c-46f2-84a8-dcd5042ec228` passed five applied storage tests and seven reader queries. The [Rust check](../../../.jait/artifacts/bible-replay-01a2bd25/applied-components.log) used the applied edit, import boundary and session lookup code with the cached database crate. The cases covered repeated edits, continued use of new events, retained journal and client identifiers, a different session, invalidated checkpoints, ambiguous or mismatched anchors, changed ownership, and rollback when the marker or a deletion was skipped. The [query check](../../../.jait/artifacts/bible-replay-01a2bd25/sql-live.py) extracted SQL from both applied readers.

The prior 34-case run `175ba651-17de-47fd-8558-b672d89a67c4` reached the queue deadline before any isolated cases ran. The [first refreshed batch](../../../.jait/artifacts/bible-replay-01a2bd25/resumed-matrix.log), `eee5ff9e-f147-4fe5-ac5a-e3621e865d7a`, captured the snapshot but rejected an explicit queue timeout above the supported maximum. The [default settings rerun](../../../.jait/artifacts/bible-replay-01a2bd25/resumed-matrix-default.log), `fa4e7f99-acb3-4c7c-9e98-7528fce5d9d5`, uses the same snapshot with the supported runner default. The [case report](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/report.json) records 35 of 37 cases passing. All four replay controls passed. The two failures were the Thread attention fixture and the saved-agent Plan Run task fixture. Neither reached the replay path.

## Warm local providers

An authenticated chat also needs a fresh ACP session after an accepted correction. The [warm reuse change](../refresh-acp-after-chat-edit/verification.md) traces the provider state that remains even after the journal readers exclude the discarded interval.

## Authenticated replay results

Inspection `d6ff9208-7352-4ad6-9b5f-bf274a6e5176` checked the current applied inputs. The frozen run `fa4e7f99-acb3-4c7c-9e98-7528fce5d9d5` matched manifest `caf6b66c368846c324eef459a5b64f4ae9a51db34f84a6b0bcafb98cea143ec7` before running these cases.

- [Restart endpoint and foreign session checks](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/033-binary_chat_session_routes.log)
- [Corrected transcript and subsequent provider request](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/034-binary_chat_session_routes.log)
- [Stale edit and unchanged follow-up context](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/035-binary_chat_session_routes.log)
- [Independent chat transcripts and provider requests](../../../.jait/artifacts/gateway-rust/matrix-batch-erwipa5s/036-binary_chat_session_routes.log)

The applied Rust component tests and SQL comparisons cover the denied and repeated storage cases. The mounted replay controls below cover the combined source with the warm ACP change.

## Mounted replay controls

The [serial gateway library run](../../../.jait/artifacts/bible-acp-edit-01a2bd25/mounted-regressions-serial.log) passed all 51 selected tests. Execution `f85204c7-5eb4-494b-bae4-79c72b87269a` confirmed Cargo exit zero and matched all 15 selected inputs before, after, and against the working tree.

The applied edit preserved the append-only journal across repeated cuts, kept newer events and rolled back denied or partial writes before publication. Native provider history and its checkpoint continued to use retained events. The authenticated replay cases above cover the next model request.
