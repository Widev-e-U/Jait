# Chat queue verification

Executions `5e7fac6f-a76b-472b-9938-6ae565a0a54f`, `e67c6005-c1c7-4843-9540-264b1168c763` and `e9590e63-0114-4c2b-b3b2-75607f4917b0` compared the [stop and steer scenario](../define-rust-gateway-product/specs/task-completion/spec.md#scenario-the-user-explicitly-stops-and-steers) with the reference and the current tests. The Rust binary test checks that the selected text runs first. The reference additionally checks the attached filename, original bytes and held sibling. The existing Rust queue identity test checks original bytes separately.

Executions `ac414909-70b7-4dfa-b7ec-25a9125641ad`, `1698e980-b423-4b5a-8005-8119cae89e08` and `466d68cd-9397-42b6-bccf-7ce659b1321b` traced selection, draining, restoration, busy sends and claim handling. The [queue store](../../../packages/gateway-rust/src/routes/chat_queue.rs) accepts only a session ID. The [stop](../../../packages/gateway-rust/src/routes/chat_runtime.rs) checks the active owner again after the selection has already changed the queue. An existing user alone is insufficient to authorize a drain. This is inspection evidence only.

Strict OpenSpec validation passed before implementation in execution `dbd6c045-106b-4bf7-8caf-eeb76d017952` on terminal `term-01a2c126-f84d-7798-8aaa-4c88cb2ac222`.

## Queue transactions

Executions `d9b8239c-9bfa-4fa9-a56a-5767a0132b48` and `fc6d0634-83b1-4aca-a374-8a73574ca5f1` applied the change and checked formatting and whitespace. Inspection `e33ac73f-d38b-4b82-a4dd-bd1d48828adc` found all nine [route checks](../../../packages/gateway-rust/src/routes/chat.rs) covering busy sends, consumed IDs, both claim paths, promotion, drain, both head checks and restoration. The [queue transaction](../../../packages/gateway-rust/src/routes/chat_queue.rs) verifies an active session and the requesting owner before queue access. Busy sends compare both nullable project fields inside this transaction. The writer commits queue and consumed IDs together. The promotion uses [withdraw_on_commit](../../../packages/gateway-rust/src/providers/steering_dispatcher.rs), which changes the ticket only after success. See inspections `a8034c00-f5a8-4543-9d34-04f24f821a24` and `00fd608d-931f-4aae-800c-eb5bfc8bb9e7`.

The first component probe could not import a private key. The [corrected probe](../../../.jait/artifacts/bible-queue-probe-01a2bd25.py) includes the source declaration. Execution `77534b7f-228f-46d6-8a2f-be4fca5afa10` on `term-01a2c12d-ef33-7a67-8e48-f46638a7b694` passed [both database checks](../../../.jait/artifacts/bible-queue-transaction-01a2bd25.log) against migrated SQLite, including a rejected write, lost ownership and project mismatch. Execution `8267ac5b-dec2-4690-81f8-9a059f1a5018` verified all seven [input digests](../../../.jait/artifacts/bible-queue-inputs-01a2bd25.sha256). These checks cover storage only. Publication, provider dispatch and stop ordering need the mounted tests.

## Selection and commit controls

Execution `d5e7ecd8-1901-48ea-8cfe-3f5dad277d46` on `term-01a2c130-2edd-7ffe-8652-babbf394cba5` passed [five selected reference tests](../../../.jait/artifacts/bible-queue-reference-01a2bd25.log) from [chat-queue.test.ts](../../../packages/gateway/src/routes/chat-queue.test.ts). They cover attached selection, pending steering selection, exclusion of a pending steer from automatic drain, a held head and different files with identical message text. Fourteen other tests were filtered out.

Inspections `f6d20053-e995-448c-a350-3422d1f57fc8`, `e851d103-07aa-4c89-866b-bf2f87ec77ad` and `08edf72f-c4a4-494c-a1d3-f71661f94d26` traced publication after commit, head readiness, original file segments and the user event projected for uploads. The [route tests](../../../packages/gateway-rust/src/routes/chat_tests.rs) check stale controllers, the provider call count, no queue publication on failure and the original attachment bytes on success. The initial trigger rejected an update before commit. Execution `3e981929-bcf5-4d15-8f4f-23e6041aacba` switched the route test to a deferred constraint and reported a formatting change. Execution `af239b50-4519-4a48-b1a1-b2f2f502851a` corrected formatting, exercised the exact trigger in SQLite and confirmed that both writes succeed before commit fails and rollback restores both values. It checked the revised input list. The component probe still covers the earlier statement failure.

## Replay mode regression

Execution `26812b01-2df3-4fdd-a4db-71f709e6725b` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` matched all 36 selected inputs before and after the [library run](../../../.jait/artifacts/bible-queue-batch-01a2bd25.log). Of 136 tests, 135 passed. The one failure compared the replayed provider selection against an absent runtime mode. Inspections `eeb6496b-ce87-49c9-8312-d596c4fdb679`, `d3c21004-d3bf-4d5a-b7ef-5872e7a75543` and `e8e3eba6-0775-4e6e-8d12-2e8a2ffac824` confirmed that [chat admission](../../../packages/gateway-rust/src/routes/chat.rs) resolves an absent preference to supervised before provider dispatch. Every other field matched. The test stopped before its final duplicate assertion.

Execution `e196932f-5e73-4151-bdd1-ce53902271c6` checked the seven original inputs and changed the expected [selection](../../../packages/gateway-rust/src/routes/chat_tests.rs) to require supervised mode. It checked the revised hashes, Rust formatting and whitespace. The new selection adds owner-default, explicit override and saved full-access regressions. Runtime policy is unchanged.

## Denial scenarios

Execution `6e827d38-4885-4d31-84b9-de73b39b3d74` isolated the passing queue cases from the failed batch. Inspections `f049bfd8-7685-42db-8e41-e1db8d1711ec` and `1235bdd8-a289-461b-b7fd-83cdc4cf99eb` checked the assertions. The storage test rejects blank, missing, foreign and archived callers and changed project fields. The mounted test changes the owner, archives the chat or removes it, then attempts claims, sends, drains and restoration. It compares both saved queue records and requires zero provider starts and zero state publications. The failed promotion case also passed with the deferred constraint. These results cover task 3.1 independently of the replay failure.

## Corrected supervised replay

Execution `6d65d664-653b-48da-90d8-1da159094eb1` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [138 tests on the frozen copy](../../../.jait/artifacts/bible-queue-supervised-01a2bd25.log). This includes both default and explicit runtime modes, saved full access, supervised replay, duplicate suppression, attached selection, stale controller denial and failed promotion. The wrapper exited 1 because the live [plan worker](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) changed after the snapshot. Inspection `b9dbaf25-1326-43fb-9bb3-00122eb795ca` found a new instruction for tasks with code graph access. All other selected inputs matched. The frozen result does not verify the new worker prompt. The next batch includes the changed worker and the memory implementation.

## Current integrated queue controls

Execution `cac6fe8c-c757-4fd2-b4e4-535f906ff398` on `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [156 gateway library tests](../../../.jait/artifacts/bible-reminders-01a2bd25/targets/library.log). All 60 selected inputs matched before and after the run. This supersedes the earlier snapshot mismatch for the selected worker input. The cases include attachment identity and order, failed promotion, stale controller denial, queued resumption, duplicate submission, held siblings, the supervised default and explicit runtime mode choices. Isolated binary replay remains open.

## Isolated gateway results

Busy admission, selected-message order and stored choices passed. Inspection `776ddb48-34d9-4b46-b136-8381f5d47fcd` found a subsequent change to comparison of a stored non-string persona. Updated controls are pending.

- [busy_chat_send_queues_and_the_finished_turn_starts_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/007-binary_thread_turns.log)
- [stop_and_send_runs_the_selected_queued_message_next_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/009-binary_thread_turns.log)
- [queued_web_send_replays_its_choices_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/010-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.

## Current mounted queue controls

Execution `477e53d8-48d1-4e90-b14c-96f852963b4b` confirmed Cargo exit zero for all 12 selected library tests and matched the nine recorded inputs against the checkout. See the [gateway test log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/queue-restart-outcome-regressions.log).

The router retained the selected attachment and the order of held siblings. It skipped a second submission of the consumed queue ID, preserved the chosen provider settings, denied stale controllers and kept pending guidance through a failed queue write. The isolated binary rerun has separate evidence.

## Current authenticated queue controls

The [seven-case gateway report](../../../.jait/artifacts/gateway-rust/matrix-batch-x5ph3240/report.json) records successful busy-send resumption, stop-and-send order and saved web queue choices on the current snapshot. The three queue cases and the existing mounted denials cover attachment identity, held siblings, duplicate suppression and refusal after authority changes. Execution `cb6eb3e9-972a-4fac-b345-c5e0b72502f8` checked all ten selected inputs. The matrix wrapper reported a stale agent-list review. Each named queue case exited successfully.
