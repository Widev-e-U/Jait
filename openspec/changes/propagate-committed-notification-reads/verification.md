# Committed notification reads

[Strict validation](tasks.md) passed before the patch in execution `49c45ab2-2ca8-4d86-aeee-8d9bcdde512f` on terminal `term-01a2c0ee-2a8a-71b9-a084-10dd1ef4ddfc`. Execution `fb928fa5-c838-4462-830c-b0edc651237f` formatted the [patch](../../../.jait/artifacts/bible-committed-reads-01a2bd25.patch) and checked applicability and whitespace. The earlier binary run used the original socket source as a review input.

## Cancellation and delivery inspection

The [worker](../../../packages/gateway-rust/crates/db/src/db/worker.rs) checks whether the response channel closed before dispatching a job. Once dispatched, it may commit after the handler has gone away. The patch submits the read as before. It schedules delivery only after the [chat receipt](../../../packages/gateway-rust/src/services/chat_notifications.rs) or [user delivery](../../../packages/gateway-rust/src/services/notification_delivery.rs) write succeeds. Dropping the returned Tokio task handle leaves the scheduled work running. No database connection moves to the delivery task.

[Socket authority](../../../packages/gateway-rust/src/ws_user_authority.rs) checks the current session owner, deletion, stored owner, exact ID and read state. A user receipt comes only from the authenticated user's delivery list. [Mobile reads](../../../packages/gateway-rust/src/routes/mobile.rs) preserve the existing authentication, malformed input, missing hub and storage error paths. [Socket delivery](../../../packages/gateway-rust/src/ws.rs) still checks scope and generation and uses bounded queues. The [mobile callback](../../../packages/gateway-rust/src/runtime/chat_completion.rs) receives the identity and read flag without the original content. Delivery cannot answer a pending question or grant consent. Existing [attention settlement](../../../packages/gateway-rust/src/runtime/session_waits_host.rs) runs on its registry thread and retains its separate synchronous order.

The [reference handler](../../../packages/gateway/src/ws.ts) broadcasts the exact owner's changed receipt and calls the phone dismissal callback synchronously. Execution `0ff95a01-6c4c-4535-8f89-ea071ade47d0` inspected this behavior and identified the independent project activity, pending question and resource worker reviews sharing the socket file. No review digests were updated.

## Isolated commit race

The [Rust probe](../../../.jait/artifacts/bible-read-probe-01a2bd25.py) applied the patch to a disposable copy. The first attempt used nightly against stable dependencies. The second needed crate visibility for the probe modules. Execution `d7097528-78d1-4439-85a4-feece83bdd61` on terminal `term-01a2c0f3-87b0-7fc3-b9f5-7723be98624e` passed using the matching stable compiler. The patched authority digest was `ddeaa6008e3c8839d9d6973c59a116867e7162da7207462156a035657baece48`.

For both chat and user receipts the probe held a real SQLite commit hook open, cancelled the requesting task, released the commit and observed one exact owner callback. A duplicate did not send again. It checked the saved state and the unaffected second receipt. A foreign owner, stale ID, cancellation behind a blocked writer and a rejected update produced no callbacks. The probe compiled the database worker, the patched read methods, the receipt modules and the relevant session queries. It used ordinary JSON serialization and excluded chat queue state. It did not mount HTTP, run a socket, contact a phone or compile the full gateway.

## Remaining checks

Run the new suspended-handler tests and existing reconnect, owner, stale, denial and mobile cases against the combined source. Confirm the related review inputs separately. The probe alone does not close these checks.

## Reference behavior and integrated test selection

Execution `f0798b8e-1406-43b5-81fb-78728b8938a0` on terminal `term-01a2c0f4-1711-7565-9ba0-381b1a7bc93f` passed the three [reference notification tests](../../../packages/gateway/src/ws-chat-notifications.test.ts). These covered chat identity, omission of sessionless chat results, and exact owner acknowledgement across restart with a second unread delivery. The earlier saved read suppressed both a duplicate acknowledgement and a repeat publication.

Execution `92a86f4e-dc97-45bf-b7ae-626f722028ca` on terminal `term-01a2c0f9-1869-7948-942c-b25d593f84ff` used the contract runner's Bun 1.4.0 fallback for the [loopback reference fixture](../../../tests/contract/drivers/notification-sync.ts). The second owner socket received the correct clearance for each reply. A stale acknowledgement left the second unread, reconnect showed the later read, and a duplicate did not invoke the phone callback again. The foreign socket received neither alert nor dismissal and the anonymous request was denied. These are TypeScript observations only.

Execution `1a8ccff8-249e-4bd5-8087-5e23d4127f2c` located 26 library filters and 16 binary cases in source and the pending patch. Include the [mobile route](../../../packages/gateway-rust/tests/binary_mobile_routes.rs), [chat, queue and attention](../../../packages/gateway-rust/tests/binary_thread_turns.rs), [project and desktop](../../../packages/gateway-rust/tests/binary_ws_messages.rs) and [paired worker](../../../packages/gateway-rust/tests/nodes/resource_workers.rs) controls. The [question registry](../../../packages/gateway-rust/tests/question_registry_snapshot.rs) is a separate integration target. Selecting cases grants no test or review credit.

## Integration

Matrix execution `20f7d196-7f32-4112-b593-4ae552887256` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` prepared the previous snapshot and passed eight preparation checks. It exited 75 after 900 seconds waiting for the shared build queue. None of its eleven binary cases ran. Execution `e3997ec0-12fc-4a9c-b59f-8869bf19f0d4` found Cargo test holder 1972566 and nine queued requests. The pre-change socket, mobile and updated provider inputs matched. The patch is now in the gateway. The [read delivery digests](../../../.jait/artifacts/bible-committed-reads-inputs-01a2bd25.sha256) supersede the earlier socket pair. Use these with the [provider](../../../.jait/artifacts/bible-quota-acp-inputs-01a2bd25.sha256) and [delivery](../../../.jait/artifacts/bible-delivery-inputs-01a2bd25.sha256) inputs.

Execution `0694ac68-1008-4ed8-abc6-532ed5376b1a` applied the patch after checking all previous inputs. Formatting, whitespace and updated digests passed. The integrated authority file matched the isolated commit test. Execution `395face8-3199-426f-a055-73a520fe4750` matched all 25 selected inputs and 18 related review files to the refreshed manifest.

## Shared WebSocket review inputs

The read-only review command in `be96d986-1943-498b-a9bc-8a5e097c65d8` exited 1. Five of nine stale records include the changed socket file. One of those also lists the already changed node credentials test. Four separate session records were already stale. No review or migration credit was changed.

Execution `19a83500-55ee-4c71-baec-70994ab847c8` on terminal `term-01a2c0fb-be9b-7480-ab13-485df2f618f7` exercised the [reference controls](../../../.jait/artifacts/bible-socket-references-01a2bd25.ts) using the migrated in-memory database, synthetic clients and a list-only worker query. Execution `ee13ffde-63a0-4ef4-a45e-6dc7d5363ef3` on terminal `term-01a2c0fc-a3cf-7f9f-aaf5-b9de7ec41b61` ran the [isolated controls](../../../.jait/artifacts/bible-socket-controls-01a2bd25.py) with the matching stable compiler. Eight Rust checks and the SQLite assertions passed.

- The reference project service listed an owner twice when that owner also held membership. The [Rust queries](../../../packages/gateway-rust/src/services/projects.rs) selected each member once, rejected the outsider, removed the revoked member and rejected an archived project. Socket dispatch still checks membership before delivery.
- The reference included an internal question alongside the owner's question in an accessible chat. The [Rust ownership check](../../../packages/gateway-rust/src/services/input_requests.rs) rejected absent, blank and foreign owners. The socket takes these filtered identities before checking the chat.
- The reference still listed the previous connection's worker registration after replacement. The [Rust registry](../../../packages/gateway-rust/src/services/node_state_manager.rs) preserved the registration for the same socket, rejected a different owner and required a new registration after replacement. The [runtime](../../../packages/gateway-rust/src/runtime/node_ws.rs) also checks the active paired identity.

These probes establish the component behavior. The composed question registry, worker and project activity tests remain necessary before reviewing the shared file for fresh evidence.

## Compiler admission

The integrated frozen check in execution `3389c7fa-a706-470a-b4ea-cc22ea4a3495` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` exited 101. The [runner evidence](../../../.jait/artifacts/gateway-rust/runs/bible-alerts-01a2bd25/frozen-source/.jait/artifacts/gateway-rust/cargo-runs/run-k53X8P/) shows compiler admission expired after 900 seconds with status 75. Executions `3771b033-193f-42e2-8be6-0e96d2411662`, `7f79eb69-e8a7-46cd-b376-0f025deac417` and `14489778-8d3b-471a-a558-728fbdc96878` identified live unit-test compile holder 2040244 and Cargo holder 1972566 with eight build waiters. The check did not reach gateway diagnostics. The selected live digests and frozen copies still matched in `a9484b02-1736-4b6c-bff4-d481ca385f56`.

## Selection correction

The combined library command `379c7bea-bfc0-4c26-9195-9dc44e894064` requests a module filter `services::chat_notifications::` with no embedded tests. Its real [receipt scenarios](../../../tests/contract/tests/gateway_rust_input.rs) live in a contract target. Execution `385071c3-2e74-4978-a8cd-c8744c212e3a` located the [corrected selections](../../../.jait/artifacts/bible-selected-01a2bd25.json) in source, including the team receipt, profile pause and question ownership tests. Keep the receipt comparisons separate. The [mobile component run](../recheck-queued-chat-pushes/verification.md#current-mobile-scenarios) already exercised these three receipt scenarios against TypeScript. Execution `f5b727a9-350e-48b9-8c6b-c96d5328893e` matched all 14 recorded inputs.

## Shared library admission

Execution `379c7bea-bfc0-4c26-9195-9dc44e894064` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` ended before any selected gateway tests ran. The [log](../../../.jait/artifacts/bible-joined-01a2bd25.log) and run Z7ulVc show exit 75 after 900 seconds. Executions `059d0037-b7bf-4361-bd7a-188ef6082a2f`, `87c68895-59b8-4ae7-a301-2c4819e8f0de` and `a4d89570-337c-4aa5-be78-07efb8a20c44` identified a matrix command holding build admission through process 2159859, five waiting requests and a concurrent library check holding compiler admission. The [current Plan Run](../require-current-plan-attempt/verification.md#working-tree-verification) and [failure](../notify-ordinary-chat-failures/verification.md#delayed-failure-after-chat-release) changes landed after this run. Use the corrected selections and a refreshed snapshot.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. A committed read dismissed once while the handler was suspended. Cancellation before dispatch and rejected writes produced no dismissal. Question and project membership checks also passed. This run preceded the saved execution wait change and excludes isolated binaries.

## Review gate after the library pass

The review check in execution `e73f1f09-7e7f-4cb2-b2f0-7a53702a6a4e` exited 1. Its [report](../../../.jait/artifacts/bible-current-reviews-01a2bd25.log) lists 15 stale records. Execution `be8aa177-211c-49aa-93fe-1bf8788e535b` matched five records to the socket input. Three share the project activity recipient case, one uses the question registry, and one needs both the current paired worker case and desktop denial case. Ten more records involve other files. The library pass does not renew those records. The required binary and registry comparisons remain pending. No review digests were updated.

## Notification contract comparison

Execution `017fd6ce-8201-46d7-8a87-c5ab82c55a5c` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [all three targets](../../../.jait/artifacts/bible-contracts-current-01a2bd25.log). Ten selected service and contract inputs matched the snapshot before and after the run. The [input suite](../../../tests/contract/tests/gateway_rust_input.rs) passed 14 cases including owner filtering, preview removal, legacy rows, eviction and question ownership. The [mobile suite](../../../tests/contract/tests/gateway_rust_mobile_push.rs) passed seven cases including the three payload comparisons. Each of these targets included four driver controls.

Inspection `312b106d-d5f9-4be4-839f-f867875c37ff` confirmed that the [socket test](../../../tests/contract/tests/notification_sync.rs) calls the [reference driver](../../../tests/contract/drivers/notification-sync.ts). It verified exactly one owner dismissal, no foreign delivery, preservation of a newer unread reply after a stale read, duplicate suppression, reconnect reconciliation and anonymous denial. The Rust binary and registry require separate runs.

## Isolated gateway results

Read clearing, reconnect ownership and the general mobile case passed. The separate routine test stopped on named zone validation. The earlier deterministic races cover the point immediately after commit.

- [completed_chat_turn_notifies_and_notification_read_clears_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/004-binary_thread_turns.log)
- [thread_completion_notification_survives_reconnect_and_is_owned_by_the_runner](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/006-binary_thread_turns.log)
- [mobile_routes_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/011-binary_mobile_routes.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.

## Supervised Chat attention

Execution `31067fc2-8034-4179-a06a-6b08d4d4409c` on terminal `term-01a2c51a-2fdf-74b1-9325-476779d9ee30` passed the [interactive attention, session waits, chat read and Thread reconnect cases](../../../.jait/artifacts/bible-acp-edit-01a2bd25/inherited-settings-attention-matrix.log). The owner saw the same approval key on both apps, with Desktop receiving native priority. Answering delivered one receipt before the clear frame and allowed the write to finish. Reconnect returned one saved receipt. Both apps cleared the independent Thread question after the answer. The other user saw no attention or receipt. The batch also reported a rejected skills fixture and a concurrent matrix review change.
