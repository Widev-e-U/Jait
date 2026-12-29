# Plan Run review capacity

[Strict validation](tasks.md) passed before implementation in execution `54139047-0eea-41f2-bf6b-f26a228dbe1f` on terminal `term-01a2c0d9-18b5-73bd-b6d4-3f7f57e2f1f7`. The nightly toolchain lacked rustfmt. Execution `4f11312f-9fbd-49b8-91ec-6d42d65891c1` used the installed formatter, checked whitespace and recorded the [new inputs](../../../.jait/artifacts/bible-review-budget-inputs-01a2bd25.sha256). These replace the three earlier Plan Run digests for subsequent checks. The eight-change compile check began on an earlier snapshot.

## Dispatch and disclosure inspection

The [authenticated routes](../../../packages/gateway-rust/src/routes/plan_runs.rs) and [mounted actions](../../../packages/gateway-rust/src/runtime/plan_tools/action.rs) share the same [run store](../../../packages/gateway-rust/src/services/plan_runs.rs). A claim still checks the owner halt, competing work, live profile and passed prerequisites before reserving providers. The [budget](../../../packages/gateway-rust/src/services/plan_runs/quota.rs) keeps the owner's backend choices in memory for one claim. A denied required check skips the candidate before its attempt counter changes. The scheduler retries exhausted windows on its existing wake. An unavailable optional review reserves no slot.

[Active work](../../../packages/gateway-rust/src/services/plan_worker.rs) holds distinct provider keys until the attempt settles or the executor exits. Cancellation alone does not release a slot while the executor is unwinding. The scheduler records only one in-flight task regardless of provider count. Deterministic gates retain precedence and a failed required local gate still skips model review.

[Native turn authority](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) checks the selected backend after attempt, repository and settings checks. The [coordinator](../../../packages/gateway-rust/src/runtime/chat_turn.rs) invokes this before each model request, including retries. The transaction closes before provider I/O. Recording progress for a finished request does not require more quota. A later work request does. A failed quota read during execution stops work. The public gate detail contains no account identifier, usage report or provider credential. A post-check change cannot withdraw an already sent request.

## Scenarios and limits

Execution `96c2a278-6729-42d7-997f-07e5b8d03abf` on terminal `term-01a2c0dc-c513-7cdd-943f-37c0b43904cf` applied the provider schema from migrations 43–45 in memory. Both test inserts and the usage reset worked with the real lookup query. Another owner and another backend returned no rows. SQLite selected the existing user and account indexes. This verifies the fixture SQL only.

Rust verification is pending. The quota tests cover serial reuse, two providers, owner isolation, an encoded route, exhausted optional and required checks and reset. The lease test changes the resolved backend, consumes capacity after claim and then cancels. The [binary review case](../../../packages/gateway-rust/tests/plans/worker_review.rs) checks zero provider traffic, an untouched required task, independently completed local work, optional denial, successful review after reset, read scope and secret redaction. Include the [ACP control](../../../packages/gateway-rust/tests/plans/worker_acp.rs). This evidence cannot establish a global reserve forecast or a policy for missing usage data.

## Worker reservation compatibility

The source check in `544d530f-3cf6-4a06-a074-e9e84d4c6b2c` detected a concurrent [worker](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) change. Comparison in `5f46d268-d1bf-4478-86c7-0fd39d042ed6` and `8bca0cb4-d49a-45e0-9806-d496464ba73a` confirmed the earlier frozen [ACP adapter](../../../packages/gateway-rust/src/services/plan_worker/agent/acp.rs) constructed a lease without its required backend field. The current source distinguishes the native backend from the external provider ID. The adapter checks the exact external reservation, live registry entry and settings. A native review slot does not authorize an external worker. Retain the concurrent correction. The [updated inputs](../../../.jait/artifacts/bible-quota-acp-inputs-01a2bd25.sha256) supersede the review budget digests and include the adapter and its binary test.

Execution `c4c5f8e9-c506-4021-bb27-336c5025893e` on terminal `term-01a2c0f7-4421-7736-831c-af7d3cfba128` passed five [isolated Rust checks](../../../.jait/artifacts/bible-quota-probe-01a2bd25.py) and the combined live digests. The first compilation paired incompatible cached Serde dependencies. The passing run used a matching pair with stable Rust. It compiled the quota module and its three tests, the typed worker and review declarations, backend encoding, provider reservation check and external reservation test from current source. A fifth case covered the same provider name under different worker types, exhaustion after reservation, another owner and reset. The fixture used explicit selections and rejects fallback settings access. It does not exercise owner defaults, the full claim transaction, cancellation, live transport or the HTTP route. Those checks require a fresh integrated run.

The [migrated store run](../recheck-plan-attempt-dependencies/verification.md#migrated-store-scenarios) passed all three quota scenarios and exercised claim with real user settings and task resolution. This extends the explicit provider probe to the store. Live lease, supervised adapter and binary review evidence remain open.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The worker rechecked available capacity after claim and preserved cancellation. The native and external reservations stayed distinct. The suite also checked review scope and rejected malformed verdicts. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

The isolated review worker held the required task under exhaustion, allowed independent checks and resumed after reset. It obeyed read limits and withheld private information. Dispatch, cancellation, supervised writes and profile revocation also passed. The test establishes the configured quota behavior only.

- [worker_review::plan_check_only_reviews_follow_deterministic_checks_and_obey_their_read_scope](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/014-binary_plans_routes.log)
- [approved_text_plan_dispatch_and_cancel_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/013-binary_plans_routes.log)
- [worker_acp::plan_tools_supervised_acp_writes_only_after_owner_consent_and_revokes_changed_profiles](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/015-binary_plans_routes.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.
