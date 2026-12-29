# Current Plan Run attempt

The [change](proposal.md) passed strict validation before test or runtime edits in execution `e3b5da81-e5c0-4607-8357-83c0cbb4e879` on terminal `term-01a2c10e-d7b4-70f8-a0d9-ffbca23e4651`.

## Reproduction and concurrent changes

The [initial tests](../../../.jait/artifacts/bible-attempt-01a2bd25-RED.log) in `dd5f45eb-7dd7-4968-8e81-38cd9bed2ab7` reproduced both failures. A cancelled attempt passed admission and settlement. Suppressing the history write also allowed the task to finish. The initial isolated fix passed 27 tests in `a8cd5ed2-e435-4daf-afdf-85bbe29ad033`.

The input check in `f2f92804-2f3c-470e-9779-ed6ea0b06e88` caught a concurrent store edit before application. Inspection in `30cfbec0-a3eb-45ca-aaff-4da01d5565fe` and `7cd4b865-270c-4261-925a-4110045f8cca` identified a new [state machine](../../../packages/gateway-rust/src/services/plan_runs/state_machine.rs), dependency reconciliation and a history write count check. Preserve these changes. With that version, the [second reproduction](../../../.jait/artifacts/bible-rebased-red-01a2bd25.log) in `7a7c11f8-4900-414f-b4ea-ec64108744fe` still admitted a cancelled claim. Settlement refused that claim and rolled back the skipped final history write. This change therefore needs only the admission and settlement identity check and the regressions.

## Isolated verification

Execution `51b0fd79-7276-4fd3-86f7-d76adc7c09c3` on terminal `term-01a2c111-bc41-7151-92b5-8db68f58e24c` passed [29 tests](../../../.jait/artifacts/bible-rebased-01a2bd25.log) after combining the new state machine with the [revised patch](../../../.jait/artifacts/bible-rebased-01a2bd25.patch). The [runner](../../../.jait/artifacts/bible-rebased-01a2bd25.py) uses the [same isolated fixture](../recheck-plan-attempt-dependencies/verification.md#migrated-store-scenarios) with the actual transition module, including its TypeScript comparison.

- A stopped, missing, renumbered, differently bound or superseded attempt, a cancelled run and a different owner failed both checks. SQLite recorded zero writes and the owner's view remained unchanged.
- A trigger skipped only the final passed history update. Settlement returned unchanged, kept the original attempt eligible and left the task view intact. Normal settlement then succeeded once and released the dependent task.
- A valid terminal failure blocked the child and left the independent task eligible. The existing halt, restart, pause, quota and dependency scenarios passed.

## Caller inspection

Executions `5aacb339-19bc-4139-a28d-ffeab0084c82` and `80962f35-ea90-4577-9cfd-e2f5e12ac207` traced the [worker](../../../packages/gateway-rust/src/services/plan_worker.rs) and [request lease](../../../packages/gateway-rust/src/services/plan_worker/agent.rs). The worker emits a settlement event only after the store reports a committed change. Workspace checks go through the same admission method as model authorization. An authorized current worker can still be interrupted on halt, pause or prerequisite change. The new check does not repair inconsistent records, undo external effects or permit another attempt. The isolated fixture does not exercise the complete binary or a provider.

## Additional transition controls

Execution `51fbb068-044f-42df-83d1-7e5656befc66` identified a new test module as the only further difference. Execution `2a087c0e-622a-41b6-907a-5ba21e7cded7` on terminal `term-01a2c114-2fb6-7a25-b360-6c5bacb15755` applied the revised patch to that updated store in a disposable copy. The [expanded runner](../../../.jait/artifacts/bible-current-01a2bd25.py) passed [33 tests](../../../.jait/artifacts/bible-current-01a2bd25.log) with Bun 1.4.0, including the [new transition controls](../../../packages/gateway-rust/src/services/plan_runs/transition_tests.rs). They cover both verification transitions, restart inspection, rejected late settlement, priority, worker limits, resource conflicts and dependency state pairs against the TypeScript scheduler. The patched store digest was `ddbcabc1aa24f1b7e9bb5e46524128266722b76311071a72f02f87365f4f41b1`. The patch has yet to be verified on the live source.

## Working tree verification

Execution `87c68895-59b8-4ae7-a301-2c4819e8f0de` applied the revised change to the checked store base. The [store](../../../packages/gateway-rust/src/services/plan_runs.rs) has the same digest as the successful candidate. The concurrent transition code stays in place. The [input list](../../../.jait/artifacts/bible-turn-current-inputs-01a2bd25.sha256) replaces earlier hashes for overlapping paths.

Execution `a90c5dc9-5aa2-4eea-8e2f-04d78dc2554e` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [33 focused tests](../../../.jait/artifacts/bible-current-live-01a2bd25.log) and matched all 15 source hashes. The migrated store refused both admission and settlement without a write for nine stale or foreign claims. A skipped history write rolled back, a valid retry released the dependent exactly once, and a valid failure left independent work available. The [worker](../../../packages/gateway-rust/src/services/plan_worker.rs) still checks the committed result before notifying. Execution `a4d89570-337c-4aa5-be78-07efb8a20c44` confirmed the [agent](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) also calls the store before authorizing work. The probe excludes the full worker runtime. Native library and binary tests remain separate.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. Stale attempts and owners could neither run nor settle. A skipped history update rolled back, valid results settled once and the profile pause still fenced late reports. This run preceded the saved execution wait change and excludes isolated binaries.
