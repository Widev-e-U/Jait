# Goal verification-pause notification verification

Strict OpenSpec validation passed in execution `768d1cd5-3ce4-463d-9294-1b1d9782825f` on terminal `term-01a2be92-1cd7-7b2a-97a1-ccd4f8fa9063` before runtime edits.

The reference turn handler checks the saved retry-pause marker and the just-settled iteration. The Rust turn handler currently routes other attention notifications through the owner-scoped chat sink. The existing sink links to the owning session and records read state before delivery. The same SQLite transaction can check the fresh pause and write its read state, since the current notification storage does not start a transaction. The mounted goal-turn test fixture can hold the provider response while the saved goal changes. Strict OpenSpec validation passed again for the clarified turn settlement design in execution `7a004b0d-c4b1-4fab-a437-a180223748ef` on terminal `term-01a2be9a-3086-729f-a948-5b524fbe9f51`.

The tightened design passed strict validation in execution `8f35383a-497e-429b-8f11-24da08cda56f` on terminal `term-01a2beab-dd8a-7d4d-8cfa-f973e8d6946c`. Source inspection confirmed that settling a turn advances the iteration, a normal settlement preserves the private pause marker, and an explicit resume removes it. The session lookup with a nonempty owner checks the stored user ID, and the notification read-state write can use the same connection and transaction as that lookup.

## Turn settlement and delivery

Strict validation passed in execution `e326b60d-a42f-4a11-be3f-b703ab75a052`. Comparing the [reference handler](../../../packages/gateway/src/routes/chat.ts) with the [Rust handler](../../../packages/gateway-rust/src/routes/chat.rs) exposed an extra condition. Rust skipped settlement when the turn began without a goal, even if a goal was created during the turn. The added scenario for this case passed strict validation before the handler change in execution `bc78d923-30a8-40cf-8795-1cb0c333dd29`.

The [goal service](../../../packages/gateway-rust/src/services/chat_loops.rs) checks the saved boolean retry marker and the just-finished iteration. The [attention writer](../../../packages/gateway-rust/src/runtime/chat_completion.rs) rechecks the owner, deletion status, goal ID, revision, pause and iteration under the write transaction. The notification state contains the ID, replacement ID, session ID and read flag. The preview comes from the goal summary. The alert does not include stored check results or the retry fingerprint. The existing owner socket and mobile delivery paths remain in use.

## Checks in progress

The focused library batch and isolated binary cases are tracked in execution `2a595b76-981c-4bf6-bd44-b5a26901434e` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2`. The [binary fixture](../../../packages/gateway-rust/tests/binary_thread_turns.rs) seeds the saved retry marker during a gated model reply. The [review tests](../../../packages/gateway-rust/src/runtime/chat_loop_gate/completion_retry_tests.rs) separately exercise generation of that marker by the mounted tool.

Scoped Rust formatting and whitespace checks passed in execution `693375c1-cec8-4a46-b7f0-02cfedd496f6` on terminal `term-01a2c071-9052-71ce-b08c-3c54de435e45`.

## Build interruption and settlement review

Execution `2a595b76-981c-4bf6-bd44-b5a26901434e` stopped with exit 1 during library test compilation. The compiler received SIGKILL after the 1,800-second compiler limit. This supplied no passing scenario evidence. The isolated binary cases and one-job library batch were resubmitted in that order in execution `3f53645a-e657-4039-aba9-0b479d3d5c98` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2`.

Inspection of the [goal service](../../../packages/gateway-rust/src/services/chat_loops.rs) found that the route selected an owner-scoped goal, then the service loaded it again without an owner. The conditional save already supports checking the owner and selected revision. The additional settlement scenario passed strict validation before preparing the fix in execution `b95b6b63-388c-4215-b272-c4c7904b638e`. The current batch predates that fix.

## Isolated verification on the selected source

Strict validation of both expanded changes passed in execution `77b6a356-2e4f-4388-95c7-773cd5e9ca61`. The two patches applied together after a clean applicability check. Scoped rustfmt and whitespace checks passed in execution `e1471426-91e8-4f1a-b1df-23c44355b696`.

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` targets five isolated cases from the private `bible-alerts-01a2bd25` snapshot. Execution `2bdc0696-eb2f-46d8-a1e6-ccea19e204b6` compared all six Rust inputs with the saved checksums, frozen manifest and frozen files. They matched the working tree at inspection time. See the isolated results below.

Execution `3f53645a-e657-4039-aba9-0b479d3d5c98` failed before compilation. After queue admission the input check detected edits to `channels_mount.rs`, `preview_origin_relay.rs` and `binary_tool_policy.rs`. Neither the binary cases nor the dependent library batch ran. Those concurrent edits were left in place.

The [turn route](../../../packages/gateway-rust/src/routes/chat.rs) and continuation error path now pass the selected state and owner into [settlement](../../../packages/gateway-rust/src/services/chat_loops.rs). The save compares the selected ID and revision and requires active status, matching owner and unchanged metadata at the SQL update. A failed save never produces a pause candidate. The tests cover owner changes, deletion, replacement, stale revisions and duplicate settlement.

## Combined library checks

Both OpenSpecs also passed strict validation in execution `7f83598c-3171-41e8-8ef8-39a4fed45376`. The [delayed reply change](../guard-delayed-chat-reply-notifications/verification.md) now shares the owner, assignment and goal checks. The library batch for the combined code is tracked in execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` on terminal `term-01a2c09e-455c-79ad-8f80-8837342a8602`. A separate room milestone edit in the team adapter was preserved. The first frozen run covers the earlier source only.


## Queue and isolated results

Execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` reached the 900-second admission deadline before compilation. The saved run record `run-BikQQD` reports exit 75. The holder inspection in `51a75195-21af-40a0-a2eb-7467c649e1d4` identified a binary matrix build. No library tests ran.

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` tested the earlier frozen source. The [matrix report](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/report.json) records individual passes for owner-only pause, private failure, goal replacement and completion/read delivery. The batch failed. The [round-limit log](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/002-binary_thread_turns.log) shows a subtraction panic before the terminal response. The runner also detected changed review inputs. The earlier cases do not verify the later reply or mobile guard. See the [call budget correction](../respect-continuous-chat-call-budgets/proposal.md).

## Source consistency

Execution `76f567d6-5f92-4459-a887-0253e0a02d0a` ran 32 passing library tests. The pause writer and changed-owner settlement checks passed. The command exited 1 because the final checksums of `routes/chat.rs` and `services/mobile_push_tests.rs` changed. These observations cannot establish a pass on the combined source. See the [frozen rerun](../recheck-persisted-user-pushes/verification.md#frozen-rerun).

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The selected turn could not advance a changed goal or owner. The storage test rechecked the owner and revision before replacing read state. Budget and ordinary turn completion retained their prior behavior. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

An existing goal and a goal started during the turn produced an owner-only pause alert with read synchronization. Private retry and gate details stayed out of the alert. Goal transitions suppressed ordinary completion. The fixture injects the retry marker. The earlier mounted tests cover its creation.

- [verification_pause_notifies_only_the_owner_once_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/000-binary_thread_turns.log)
- [goal_changes_during_chat_turn_suppress_completion_notifications](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/003-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
