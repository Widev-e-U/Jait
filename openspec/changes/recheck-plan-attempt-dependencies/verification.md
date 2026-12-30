# Plan Run prerequisite verification

Strict validation passed in execution `0e273e00-b644-4ff6-bc8d-02dcb544ccad` on terminal `term-01a2c0cd-a542-7e16-bd8c-589bdf4e636f` before implementation. Formatting and whitespace checks passed in executions `0c02798a-d9cc-4653-86ef-dc5315647aab` and `65a338f7-f7eb-4688-aea7-f387d37dabdf`.

## Authority and execution

The [HTTP resume route](../../../packages/gateway-rust/src/routes/plan_runs.rs) authenticates before invoking the store. A conflict does not trigger a worker wake or a run update. The [tool](../../../packages/gateway-rust/src/runtime/plan_tools/action.rs) uses the same transaction logic after its reviewed action checks. [Resume](../../../packages/gateway-rust/src/services/plan_runs.rs) looks up the owner before evaluating prerequisites. It checks every decision against the same saved task rows before writing any. The new conflict does not disclose prerequisite reports. An owner may still decline a retry.

The [worker](../../../packages/gateway-rust/src/services/plan_worker.rs) and [agent](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) use the existing admission checks for workspace, model and tool work. The original owner, halt, profile, pause and attempt checks precede the new comparison. The settlement transaction repeats that comparison. Only the matching running attempt can be interrupted. A rejected outcome has no report or verification payload and cannot release a pending child. A retry takes new summaries at claim. External work already performed still requires inspection. This does not invalidate unrelated completed outputs or test external artifact equivalence.

## Checks

Execution `7278133b-69fa-4af5-a3e5-63e3e029a6a6` ran the exact dependency query against the [migration schema](../../../packages/gateway-rust/crates/db/src/db/migrations.json) in memory. Same-run selection preserved the requested order, distinguished eight non-passed states and a missing row, and exposed changed and removed summaries. SQLite used the run and task primary key. This checks the query only.

The new store scenarios cover a multi-decision retry with one stale dependency, foreign denial, restored eligibility, explicit failure, current and missing summaries, late duplicate settlement, downstream waiting and independent progress. Rust execution remains pending.

## Migrated store scenarios

Execution `28486803-09a9-43a1-ba79-ad63b89284ce` on terminal `term-01a2c10d-4a88-7b75-a9a3-8c39949465a3` passed all 24 [store checks](../../../.jait/artifacts/bible-scheduler-01a2bd25.log) with [this isolated runner](../../../.jait/artifacts/bible-scheduler-01a2bd25.py). The first compile lacked the number formatter dependency, which the runner now selects from the same cached Cargo fingerprint. The source digest for the store was `caf93027cdcc8e060627a508b18d68024f68b51675a4de8c86ef550748bcd029`.

- `plan_retry_keeps_inspection_when_a_prerequisite_is_missing_or_unpassed` rejected a foreign owner and rolled back the entire mixed decision. Explicit failure still worked. Restoring a passed prerequisite allowed attempt two with the new summary.
- `plan_attempt_rechecks_prerequisites_before_work_and_settlement` rejected changed state, deletion, replacement and removal of the summary. History showed one interruption without a report or verification payload. The child waited and independent work ran.
- `plan_attempt_accepts_current_dependencies_with_or_without_notes` accepted both current cases. Other controls covered the queue limit, worker eligibility, halt, cancellation and restart inspection.

The runner compiles the full store, its embedded scenarios and real quota, settings and worker resolution code with the cached database and core libraries. It runs migrations in memory. It uses a path-only workspace type, refuses external adapter launch and includes only the file-check parser and profile validator needed here. These scenarios exercise claim, retry, admission and settlement. They do not prove full gateway integration, repository effects or remote calls. The [attempt ownership change](../require-current-plan-attempt/proposal.md) addresses a distinct inconsistency between a task pointer and its attempt history.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The store refused dispatch and retry with missing prerequisites, checked inputs at settlement and retained independent ready work. This run preceded the saved execution wait change and excludes isolated binaries.

## Authenticated retry and restart scenarios

Execution `571c3f3e-63ea-49bf-8041-6724fbc97543` on terminal `term-01a2c793-32fc-72e6-9fe8-52254ba7f18f` passed strict validation of the authenticated retry scenario before the binary test was added. [Validation log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/plan-retry/pre-test-openspec-Ji3TpI.log)

The first run stopped at the initial status read because the fixture omitted required fields from the saved task definition. The corrected fixture uses the persisted task format. Execution `7c77862d-0778-4ee7-a71b-c036600b13d4` on the same terminal passed both isolated binary cases. The matrix verified its frozen inputs and the test, route, store and worker matched the selected live source digests after execution. [Runtime log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/plan-retry/authenticated-retry-fixed-2c1mES.log) · [Matrix report](../../../.jait/artifacts/gateway-rust/matrix-batch-xm5abhwt/report.json)

- The retry case returned 401 to an anonymous request and 404 to another account. The owner's retry with a failed prerequisite returned 409 and left the entire run and attempt history intact. After restoring the prerequisite, the same route accepted the retry. Attempt two passed the repository file check and the original interruption remained in history.
- The restart case recovered the in-progress attempt as interrupted, preserved earlier completed work and retained the cancellation and the original attempt across a second restart.

The retry case uses a check-only task against an owned fixture repository. The store and worker scenarios above cover prerequisites that change during an active attempt. [Binary tests](../../../packages/gateway-rust/tests/binary_plans_routes.rs)
