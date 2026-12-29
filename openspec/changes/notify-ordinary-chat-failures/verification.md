# Ordinary chat failure verification

[Decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) preserves system notifications for chat results. The [reference route](../../../packages/gateway/src/routes/chat.ts) sends fixed copy for failures, keeps the chat replacement identity, and excludes aborted, goal and assigned turns. The [Rust route](../../../packages/gateway-rust/src/routes/chat.rs) persisted the terminal error without reporting it through the completion sink. The turn lease also cancels the shared token during normal cleanup. Explicit cancellation therefore needs to be checked before passing the lease to persistence.

The [team adapter](../../../packages/gateway-rust/src/runtime/team_chat_mount.rs) maps some failed reads to missing data. A failure alert needs a fallible lookup before replacing any existing read state. A standalone SQLite check of the drafted query passed in execution `d91bc208-7b93-41c3-954e-34907ac33e8a`. It covered owner and foreign accounts, running delivery priority, the most recent delivery, no assignment and a lookup failure. Gateway verification remains open.

Strict validation passed in executions `693375c1-cec8-4a46-b7f0-02cfedd496f6` and `b95b6b63-388c-4215-b272-c4c7904b638e` before preparation of the Rust edits. The [mobile delivery path](../../../packages/gateway-rust/src/services/mobile_push.rs) retains the ordinary chat recipient and preference checks. No external push was sent.

## Isolated verification on the selected source

Strict validation of both expanded changes passed in execution `77b6a356-2e4f-4388-95c7-773cd5e9ca61`. The two patches applied together after a clean applicability check. Scoped rustfmt and whitespace checks passed in execution `e1471426-91e8-4f1a-b1df-23c44355b696`.

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` targets five isolated cases from the private `bible-alerts-01a2bd25` snapshot. Execution `2bdc0696-eb2f-46d8-a1e6-ccea19e204b6` compared all six Rust inputs with the saved checksums, frozen manifest and frozen files. They matched the working tree at inspection time. See the isolated results below.

The [turn route](../../../packages/gateway-rust/src/routes/chat.rs) excludes shutdown, explicit cancellation, round limits, failed stream writes, event consumer failures and persistence errors. A failure requires a durable error event and an ordinary settlement. [Failure storage](../../../packages/gateway-rust/src/runtime/chat_completion.rs) rechecks owner, goal and [team assignment](../../../packages/gateway-rust/src/runtime/team_chat_mount.rs) before replacing the read state in a single transaction. Its failure variant carries no provider response, prompt, model or summary input.

The [socket hub](../../../packages/gateway-rust/src/ws.rs) limits fan-out to the owner and session. The [snapshot and read handlers](../../../packages/gateway-rust/src/ws_user_authority.rs) check access and the current notification identity. [Mobile delivery](../../../packages/gateway-rust/src/services/mobile_push.rs) lists only enabled registrations for that user and retains the fixed failure title and body. This was source inspection. No external notification or live device test was performed.

## Combined library checks

Both OpenSpecs also passed strict validation in execution `7f83598c-3171-41e8-8ef8-39a4fed45376`. The [delayed reply change](../guard-delayed-chat-reply-notifications/verification.md) now shares the owner, assignment and goal checks. The library batch for the combined code is tracked in execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` on terminal `term-01a2c09e-455c-79ad-8f80-8837342a8602`. A separate room milestone edit in the team adapter was preserved. The first frozen run covers the earlier source only.


## Queue and isolated results

Execution `d6f2f65f-01f3-4f75-96d6-f2530908b5a1` reached the 900-second admission deadline before compilation. The saved run record `run-BikQQD` reports exit 75. The holder inspection in `51a75195-21af-40a0-a2eb-7467c649e1d4` identified a binary matrix build. No library tests ran.

Execution `f104ee14-ef2c-4444-b255-816ca59a3a92` tested the earlier frozen source. The [matrix report](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/report.json) records individual passes for owner-only pause, private failure, goal replacement and completion/read delivery. The batch failed. The [round-limit log](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/002-binary_thread_turns.log) shows a subtraction panic before the terminal response. The runner also detected changed review inputs. The earlier cases do not verify the later reply or mobile guard. See the [call budget correction](../respect-continuous-chat-call-budgets/proposal.md).

## Source consistency

Execution `76f567d6-5f92-4459-a887-0253e0a02d0a` ran 32 passing library tests. Error selection, fixed public wording and preservation of prior state after assignment or authority changes passed. The command exited 1 because the final checksums of `routes/chat.rs` and `services/mobile_push_tests.rs` changed. These observations cannot establish a pass on the combined source. See the [frozen rerun](../recheck-persisted-user-pushes/verification.md#frozen-rerun).

## Delayed failure after chat release

Strict validation passed before the extension in execution `9ba7bb91-479d-414d-ab01-53a570f6bb77` on terminal `term-01a2c115-d515-7c73-8fcc-aa7a2868ec9c`. Inspection in `7f88cc0a-221b-4409-8ad7-9c8d83b927e4` and `f1d4caaa-0d31-4738-b3f9-23fd213b61ee` confirmed the [store](../../../packages/gateway-rust/src/runtime/chat_store.rs) anchors a pre-request error to its terminal log ID. The [route](../../../packages/gateway-rust/src/routes/chat.rs) now passes the original turn and project for either outcome. In the [sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs), one immediate transaction verifies the current turn, original owner and project, goal and assignment, and the saved error type before storing the receipt. The query returns only a boolean about the payload. Failures still bypass the model and reply queue check. Only a committed receipt leads to publication.

Execution `f50eff13-2db0-4c50-957c-10fa52ec2b3f` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [three focused tests](../../../.jait/artifacts/bible-failure-probe-01a2bd25.log). A later started, interrupted or finished turn, missing or wrong event, changed project, owner, team or goal preserved the prior receipt. A terminal-only error and a queued follow-up with an unchanged paused goal remained eligible. The [probe](../../../.jait/artifacts/bible-failure-probe-01a2bd25.py) compiles the working guard, lifecycle schema, queue parsing and team query against cached gateway services. Profile selection is outside the fixture. Execution `29f4a2a1-3ea3-43eb-ae78-60d957f53587` rechecked all four inputs and Rust formatting. These checks do not exercise the HTTP route or socket publication. Both remain in the integrated batch.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The delayed failure, private wording, authority, assignment, terminal persistence and continuation suppression checks passed. The transport tests remain separate. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

Failure produced one owner alert, excluded private diagnostics and prompt text and synchronized the receipt. Cancellation and an active loop suppressed ordinary failure delivery. Separate goal and team controls passed.

- [failed_chat_notifies_only_the_owner_without_provider_details](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/001-binary_thread_turns.log)
- [goal_changes_during_chat_turn_suppress_completion_notifications](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/003-binary_thread_turns.log)
- [team_assignment_during_a_reply_suppresses_the_ordinary_alert](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/005-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
