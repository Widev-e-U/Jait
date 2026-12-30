# Persisted user notification verification

Strict OpenSpec validation passed before the implementation in execution `f9e23659-3b28-4bc1-a53f-0dd679865681` on terminal `term-01a2c0b5-7df8-79d1-80dd-aa20b7c2cb10`. Execution `de395688-5e71-4b79-86a7-3000a79a7613` applied the reviewed patch after checking it against the current files. The attention fixture keeps the new agent field. Execution `ea9a0acc-a807-4ea8-9c47-c707a02c7903` added positive alarm and attention payload checks and recorded the [selected inputs](../../../.jait/artifacts/bible-delivery-inputs-01a2bd25.sha256).

## Dispatch inspection

[Thread completion](../../../packages/gateway-rust/src/routes/threads.rs) publishes the notification once for its owner. [Team notification](../../../packages/gateway-rust/src/runtime/team_notify.rs) commits the direct chat message and delivery before invoking the same [owner sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs). Both producers pass the saved ID and object. An authenticated [mobile read](../../../packages/gateway-rust/src/routes/mobile.rs) or [WebSocket read](../../../packages/gateway-rust/src/ws.rs) removes the payload and retains the ID. Repeated publication therefore stays suppressed.

The [delivery ledger](../../../packages/gateway-rust/src/services/notification_delivery.rs) checks the owner's existing seven-day list for exactly one matching entry with the original payload and no external marker. The [mobile service](../../../packages/gateway-rust/src/services/mobile_push.rs) rechecks each selected device, owner, enabled flag and token in the same read transaction as any required receipt, after credential acquisition. It shares the pending object across device attempts. No additional copy is persisted. An error exits before provider handoff. The transaction closes before the request. A later change cannot recall a request already handed off. The public independent payload method and dismissals require current registration without an unread receipt.

## Scenario evidence

The [injected transport tests](../../../packages/gateway-rust/src/services/mobile_push_tests.rs) hold credential acquisition to change read state, stored content, retention, ownership, device registration and storage availability. Eligible controls inspect the outgoing payload and read synchronization. The [comparison tests](../../../tests/contract/tests/gateway_rust_mobile_push.rs) separately compare the public payload builder with TypeScript. No live push provider or personal device is required.

## Frozen rerun

Execution `aaf6ae9c-4899-4db4-9c8f-20c825e275af` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` targets the combined library cases on a named snapshot. Verification remains open until the focused, comparison and isolated cases have been checked.

The command above stopped at build admission after 900 seconds (exit 75 from the queue). No tests ran. Executions `0986805b-a4b5-4b30-b48b-706de97e31e7` and `a5b04d78-afe2-439b-b0e4-98f9b868ae03` confirmed matching live inputs, an active Cargo build under holder 1779682 and nine queued lock requests. The next snapshot also includes reconnect ordering and Plan Run dependencies. A separate metadata check can detect compile errors during contention. It cannot verify behavior.

## Combined source checks

Execution `6956a61b-ea10-476d-82ae-90aa8c5a32ab` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` completed the frozen Rust check including tests with warnings. It checked the eight changes through [attempt dependencies](../recheck-plan-attempt-dependencies/verification.md) before the [review budget](../budget-plan-model-reviews/verification.md) edits. No tests ran during that check.

Before the next binary run, `74076a3e-0f71-4a62-807b-7fe1d28d87ab` found five existing stale review records for session routes and node credentials. The review command failed. No record or coverage credit was updated. Execution `520cad5e-f1a3-4bd7-a82d-f7e8addef322` identified a timed build holding the shared queue. The focused runner retains its normal admission limit and review drift checks.

Execution `348cc8ec-07ae-48e2-854a-c0fa49536cac` checked the refreshed snapshot against [delivery](../../../.jait/artifacts/bible-delivery-inputs-01a2bd25.sha256), [reconnect](../../../.jait/artifacts/bible-notice-order-inputs-01a2bd25.sha256) and [review budget](../../../.jait/artifacts/bible-review-budget-inputs-01a2bd25.sha256) digests. Execution `532a2868-cf9c-4a03-9172-7e95b0743a06` confirmed that the mobile case includes foreign and expired reads, duplicate dismissal, an independent unread Thread delivery and owner reconnect. These source checks do not establish runtime success.

The [current component and TypeScript comparisons](../recheck-queued-chat-pushes/verification.md#current-mobile-scenarios) passed on the updated transport tests. The saved user cases required the exact owner's unread payload, rejected replacements, expiry and unavailable storage, and kept independent sends subject to a registration check. Session waits, the Thread binary and mounted mobile reads still need integrated verification.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The owner-only team retry shared one message and receipt. The library rejected replaced, expired, missing and foreign delivery and exercised read suppression for session waits. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

The Thread receipt, reconnect, per-client attention and general mobile route checks passed. The separate push registration and routine case failed at zone validation.

- [completed_chat_turn_notifies_and_notification_read_clears_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/004-binary_thread_turns.log)
- [thread_completion_notification_survives_reconnect_and_is_owned_by_the_runner](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/006-binary_thread_turns.log)
- [attention_follows_consent_and_questions_per_client_app_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/008-binary_thread_turns.log)
- [mobile_routes_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/011-binary_mobile_routes.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.

## Current Thread and mobile results

Execution `fa4e7f99-acb3-4c7c-9e98-7528fce5d9d5` on terminal `term-01a2c4fb-691f-72b4-877f-c938a3343cf5` passed the [authenticated mobile routes, push registration and routine, Thread reconnect and chat read checks](../../../.jait/artifacts/bible-replay-01a2bd25/resumed-matrix-default.log). The [interactive Chat and Thread attention rerun](../propagate-committed-notification-reads/verification.md#supervised-chat-attention) passed in execution `31067fc2-8034-4179-a06a-6b08d4d4409c`. The [earlier mobile comparison](../recheck-queued-chat-pushes/verification.md#current-mobile-scenarios) exercised the current payload and device checks against the reference fixture.
