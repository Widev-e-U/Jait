# Delayed reply verification

Strict OpenSpec validation passed before the Rust changes in execution `e22a8744-7b62-418f-a0ba-dda56f989700` on terminal `term-01a2c099-9851-7395-bc9f-a0fa949b8963`.

The [reference handler](../../../packages/gateway/src/routes/chat.ts) cancels the previous notification summary when the next turn begins. The [Rust route](../../../packages/gateway-rust/src/routes/chat.rs) releases its lease before the optional model call. It now supplies the original project ID and path, and the [turn store](../../../packages/gateway-rust/src/runtime/chat_store.rs) supplies the persisted turn ID. The route excludes handoffs, assigned work at entry and turns with a nonordinary settlement.

The [reply guard](../../../packages/gateway-rust/src/runtime/chat_completion.rs) compares durable request order and checks assignment, owner, project, goal and queue before the optional model call. A separate immediate transaction repeats the checks and saves the read identity together. Neither transaction spans a provider request or socket delivery. A superseded summary cannot be published through this write. A model call already in progress may still finish. This implementation preserves the existing provider choice and the queue's parked steering exception.

Execution `8431936c-4964-41cf-92bb-640c38f5e5f2` tested the query extracted from the implementation against the production lifecycle schema in memory. It accepted the current completed turn and ignored another session. It rejected stale, absent, foreign and ambiguous records, a missing terminal record ID and turns superseded by started, interrupted or completed work. SQLite selected the existing turn ID and recent-turn indexes. This check covers the query only.

Formatting and whitespace checks passed in execution `3e427074-8aae-49ca-8e49-b9145d41a15e`. The library batch for all three changes is tracked in execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` on terminal `term-01a2c09e-455c-79ad-8f80-8837342a8602`. The earlier binary snapshot predates this guard. A fresh run must include `team_assignment_during_a_reply_suppresses_the_ordinary_alert` alongside the existing reply, failure, pause, goal and round-limit cases.


## Queue and isolated results

Execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` reached the 900-second admission deadline before compilation. The saved run record `run-BikQQD` reports exit 75. The holder inspection in `51a75195-21af-40a0-a2eb-7467c649e1d4` identified a binary matrix build. No library tests ran.

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` tested the earlier frozen source. The [matrix report](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/report.json) records individual passes for owner-only pause, private failure, goal replacement and completion/read delivery. The batch failed. The [round-limit log](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/002-binary_thread_turns.log) shows a subtraction panic before the terminal response. The runner also detected changed review inputs. The earlier cases do not verify the later reply or mobile guard. See the [call budget correction](../respect-continuous-chat-call-budgets/proposal.md).

## Source consistency

Execution `76f567d6-5f92-4459-a887-0253e0a02d0a` ran 32 passing library tests. The delayed reply authority and turn checks passed, as did the lease release and queue regression. The command exited 1 because the final checksums of `routes/chat.rs` and `services/mobile_push_tests.rs` changed. These observations cannot establish a pass on the combined source. See the [frozen rerun](../recheck-persisted-user-pushes/verification.md#frozen-rerun).

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The delayed reply test covered a current turn, later requests, ownership, assignment, project, queue and goal changes, and failed lifecycle lookup. The release-before-notification route test also passed. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

The owner received and cleared the ordinary alert. A busy turn drained queued work. Goal changes and a team assignment suppressed the alert. The earlier delayed storage tests cover the recheck at commit. A later change to stored queue persona comparison is tracked separately.

- [completed_chat_turn_notifies_and_notification_read_clears_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/004-binary_thread_turns.log)
- [busy_chat_send_queues_and_the_finished_turn_starts_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/007-binary_thread_turns.log)
- [goal_changes_during_chat_turn_suppress_completion_notifications](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/003-binary_thread_turns.log)
- [team_assignment_during_a_reply_suppresses_the_ordinary_alert](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/005-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
