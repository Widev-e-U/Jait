# Continuous tool allowance verification

Execution `27036850-898c-4a48-9b7f-9362d21859cd` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed strict OpenSpec validation before the implementation. The [original failure](../../../.jait/artifacts/gateway-rust/matrix-batch-vinnc25w/002-binary_thread_turns.log) came from the same coordinator source as the working tree, compared in execution `e9783dda-890b-4975-b1be-593d529929be`.

## Inspection

[Settings chat](../../../packages/gateway-rust/src/runtime/chat_settings.rs) configures a checkpoint interval and a per-round allowance. The [coordinator](../../../packages/gateway-rust/src/runtime/chat_turn.rs) previously admitted the current round, then subtracted cumulative calls again to reserve nested work. A continuous chat that used its allowance across previous rounds could panic in a checked build. The new reservation uses checked subtraction once per direct call or batch step. It fails before persisting the assistant tool list or dispatching a partial batch. The work ledger consults the same available allowance. Nested invocations still charge the remainder and cumulative usage and check authority before dispatch. Bounded factories retain the turn-wide cap. Timeouts, history limits, cancellation and authorization remain in force.

The older binary fixture expected a four-round limit and kept issuing tool calls until stopped. The [bounded HTTP test](../../../packages/gateway-rust/src/routes/chat_tests.rs) now verifies that hard stop, replay, silent completion and successful follow-up using its three-round factory. The [settings-backed binary case](../../../packages/gateway-rust/tests/binary_thread_turns.rs) requests five tool rounds, checks the checkpoint prompt, expects one final notification, compares replay and sends a follow-up. Neither test needs a live model.

## Checks

Execution `ae960b7b-e20f-4280-afb0-cec652e9ff50` compiled the two reservation expressions extracted from the implementation with overflow checking. All 92,160 combinations of both modes, allowances 1 through 128, prior usage and one or two groups of steps agreed with wider integer arithmetic, including oversized inputs. This isolates arithmetic only. Formatting and whitespace checks passed in `43509ca8-86ee-43c7-8a7d-5f5145ede295`.

The combined library checks are tracked in `76f567d6-5f92-4459-a887-0253e0a02d0a` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2`. Coordinator, HTTP and isolated runtime results remain pending.

## Source consistency

Execution `76f567d6-5f92-4459-a887-0253e0a02d0a` ran 32 passing library tests. The continuous coordinator, nested limits, cancellation, revocation and bounded HTTP case passed. The command exited 1 because the final checksums of `routes/chat.rs` and `services/mobile_push_tests.rs` changed. These observations cannot establish a pass on the combined source. See the [frozen rerun](../recheck-persisted-user-pushes/verification.md#frozen-rerun).

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The coordinator renewed continuous deadlines and call allowances without losing bounded, nested, cancellation or revocation controls. A limited HTTP turn still offered continuation without an alert. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

The settings-backed gateway completed six model requests with a two-round interval. It sent the final alert once and replayed the same terminal result. The ordinary completion and read control also passed.

- [continuous_chat_notifies_only_after_the_final_answer](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/002-binary_thread_turns.log)
- [completed_chat_turn_notifies_and_notification_read_clears_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/004-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
