# Rust migration readiness

**Retirement is blocked.** The source coverage check failed and the current Rust migration run is unverified. Target review is 11 January 2027. See the [audit and acceptance checklist](migration-audit.md).

## Initial evidence — 28 December 2026

The checkout was based on `c74d0d90f` with local Rust changes. These observations describe the working tree. A release candidate still needs its own results.

| Check | Observation | Next verification |
| --- | --- | --- |
| [Native coverage preflight](../../../packages/gateway-rust/tooling/check-native.mjs) | `node packages/gateway-rust/tooling/check-native.mjs --preflight` exited 1. The live inventory has 539 entries against 524 recorded. Missing mappings include agent work, terminal setup and input redaction. | Reconcile source changes with reviewed implementation and tests. Rerun preflight. Mapping gaps alone do not establish broken behavior. |
| [API inventory](../../../packages/gateway-rust/docs/api-inventory.json) | 754 of 756 entries mapped. Two event classifications remain open in the audit. | Verify actual producers, consumers and test results. |
| [Report tests](../../../tests/contract/tooling/flow-report.test.mjs) | `node --test tests/contract/tooling/flow-report.test.mjs` passed four checks. | These check reporting logic only. |
| [Migration suite](../../../tests/contract/README.md) | The latest local Bun report found was dated 15 December with 45 passes. No Rust report was found in `.jait/artifacts/migration-suite/`. | Run comparable fixtures on both pinned revisions and document blocked cases. |
| Live use, performance and recovery | No candidate-specific evidence verified here. | Collect representative usage, compare performance and rehearse recovery before sign-off. |

## Incident tracking

For each distinct issue record build, affected workflow, impact, fallback use, evidence, cause, authorization, corrective action, regression result and remaining risk. Reopen on recurrence. Alert the owner promptly for blocked essential work, data or permission risk, unexpected fallback or failed recovery. Group repeated alerts until the impact or required decision changes.

## Adaptive monitoring during the trial

| Trigger | Response | Evidence to retain |
| --- | --- | --- |
| Routine activity | Observe authorized error, latency, restart and fallback signals without continuously running an agent or full suite. | Build, observed interval and signal availability |
| New failure | Group repeated symptoms by build and workflow. Reproduce in isolation and verify authorized fixes. | Impact, reproduction, before and after results |
| Scheduled review | Check for stale or missing coverage and run relevant regressions even without incident reports. | Last successful check, revision, skipped cases and reason |
| Resource pressure | Protect active conversations, defer heavy checks and reassess on capacity recovery. | Pending check, reason and next trigger |

The repository defines [migration contracts](../../../.github/workflows/gateway-migration-contracts.yml), [Rust baseline checks](../../../.github/workflows/rust-component-baseline.yml) and [contract checks](../../../.github/workflows/contract.yml) for code changes or manual runs. These files do not declare a recurring schedule. The [Rust scheduler](../../../packages/gateway-rust/src/scheduler/service.rs) provides scheduling infrastructure. A running stabilization job and live diagnostic coverage remain unverified. Owner approval for retirement is pending.

## Native inventory preflight

The updated native coverage preflight passed with 539 reference, recorded and live entries and zero issues in execution `8f9e81fb-eb9f-4e3d-85c8-4f4c77e9b487` on terminal `term-01a2be79-2ade-7f21-923e-b9f2129437bc`. The candidate runtime and live release gates still require their own evidence.
