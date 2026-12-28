# Rust gateway retirement audit

**Status — open.** Prove that supported workflows and data survive replacement of TypeScript. This plan defines the gate. It does not certify the candidate.

## Approach

An interface count is cheap to refresh but misses user journeys. A manual workflow list explains intent but can drift from source. Join a reviewed workflow register to the generated inventory and actual test results. Keep product decisions outside generated files. Use the [retirement requirements](specs/gateway-retirement/spec.md) as the acceptance contract.

## Starting evidence

The [inventory guide](../../../packages/gateway-rust/API-INVENTORY.md) distinguishes test mapping from passing execution. The checked [inventory](../../../packages/gateway-rust/docs/api-inventory.json) mapped 754 of 756 entries at initial review. These are interface candidates, not a count of capabilities. Recompute for each candidate.

| Candidate | Existing evidence | Outstanding review |
| --- | --- | --- |
| `chat.shutdown` | [Node recovery tests](../../../packages/gateway-rust/tests/thread/node_recovery.rs) check that an internal marker stays out of recovered history. | Trace the TypeScript producer and consumers. Establish whether a positive delivery case exists or document an internal-only classification. |
| `resource.worker-changed` | [Web client](../../../apps/web/src/hooks/useUICommands.ts) listens for it. [Rust tests](../../../packages/gateway-rust/tests/binary_ws_messages.rs) check absence in a restricted workflow. | Identify the expected producer and test the permitted refresh path. Record a client-only exclusion only if supported by evidence. |

## Ordered work

1. **Baseline.** Pin the reference and candidate revisions. Run `node packages/gateway-rust/tooling/api-inventory.mjs --check` and compare the [generated inventory](../../../packages/gateway-rust/docs/api-inventory.json) with [contract interfaces](../../../tests/contract/interfaces.json), the [older route inventory](../../../docs/gateway-rust-api-inventory.json) and actual TypeScript entry points. Reconcile differences by identity and scope. Check dynamic tools, background jobs, platform-specific clients and data-only behavior separately.
2. **Register.** After step 1, create `capabilities.json` beside this plan. Review one workflow family per pass. Record ID, actor, goal, source sites, interface keys, clients, dependencies, disposition, reason, approval, user and data impacts, spec links, Rust paths, test IDs and result references. Allow multiple interfaces per workflow and multiple workflows per interface. Keep undecided entries open. Require evidence for exclusions.
3. **Behavior.** After step 2, extend [migration cases](../../../tests/contract/migration-cases.json) and the [contract suite](../../../tests/contract/README.md) per family. Run `bun run test:gateway:migration --backend bun` and `bun run test:gateway:migration --backend rust` on equivalent fixtures. Compare outcomes, API errors, streams, authorization and side effects. Add real client journeys beyond the Linux suite. Document approved differences and supported client versions.
4. **Data and recovery.** In parallel with step 3, exercise [database migrations](../../../packages/gateway-rust/crates/db/src/db/migrations.rs) on isolated representative copies. Test interrupted upgrades, restart, backup restoration and rollback after new writes. Compare schema versions, record counts, relationships, attachments, permissions and jobs. If older code cannot read migrated storage, rehearse a compatible restore and reconciliation path before switching traffic.
5. **Performance and reliability.** In parallel with steps 3–4, agree on workloads, hardware, concurrency, duration and acceptance limits. Compare both gateways under identical load. Measure first response and completion latency including slow requests, memory, CPU, throughput, errors and recovery time. Exercise sustained load, disconnects, restarts and provider failures. Keep missing thresholds visible.
6. **Decision.** After steps 3–5, add a release check alongside [migration reporting](../../../tests/contract/migration-report.mjs). Reject missing or duplicate IDs, unexplained inventory drift, unapproved removals, stale results and failed or skipped required checks. Test the gate with both complete and deliberately incomplete records. Produce a revision-specific report with blockers, commands, results, rollback evidence and the owner's cutover decision. Recheck changes to either gateway before final retirement.

## Controlled cutover

Track the revision, active gateway, last verified stage and evidence for each transition. If implemented in Rust, use an explicit state enum with exhaustive transitions and return a typed error when a prerequisite fails. Reconcile actual process and storage ownership after interruption before retrying.

1. **Ready to switch.** Complete steps 1–6 above for the candidate. Record the approved workload, monitoring window, thresholds and recovery triggers. Use the [local switch trial](../../../docs/local-gateway-handoff.md) and [disposable handoff check](../../../scripts/check-gateway-handoff.mjs) as rehearsal inputs. Extend coverage to rollback after Rust writes and pending external work. A clean disposable trial alone cannot certify live migration.
2. **Switching.** Drain or account for active work, verify a recoverable checkpoint and stop the outgoing writer and scheduler. Keep recovery access independent of the primary gateway. Check ownership before activating Rust. Verify client reconnect, pending approvals and scheduled work.
3. **Rust primary.** Keep TypeScript inactive and recoverable. Compare real chat, tool, Thread and background activity with the baseline. Record errors, response latency, resource usage, missed or duplicate work and data discrepancies. Report missing workloads explicitly.
4. **Recovery if needed.** Apply preapproved triggers and recovery limits. Stop conflicting writes, reconcile new data and verify fallback compatibility before switching back. If unsafe, pause for intervention. Revalidate affected checks before another cutover.
5. **Retired.** Record the separate owner decision after live evidence passes. Remove the TypeScript runtime dependency and fallback selector. Verify Rust-only deployment and restore. Retain historical evidence according to policy.

## Retirement review for 11 January 2027

Track live findings, corrective work and remaining blockers in the [readiness report](migration-readiness.md).

**Target observation window:** 28 December 2026 to 11 January 2027. Record actual Rust usage and revisions separately. The target date alone establishes neither continuous use nor approval.

| Evidence | What to bring to review | Initial status |
| --- | --- | --- |
| Everyday work | Dated examples of completed owner workflows, including any fallback or workaround | Pending |
| Sustained stability | Active usage periods, failures, lost or duplicate work, fixes and repeat observations | Pending |
| Automated regressions | Candidate revision, executed suites, failures, skips and results for corrected workflows | Pending |
| Performance | Comparable Rust and TypeScript workloads, latency, throughput, memory and CPU against agreed limits | Pending |
| Recovery | Observed restart, interrupted work, migration and rollback checks with data reconciliation | Pending |
| Owner decision | Explicit approval or deferral after reviewing the evidence and remaining audit gaps | Pending |

For each incident record the date, build, affected workflow, impact, whether TypeScript was needed, corrective action and evidence from a subsequent Rust run. Use authorized references rather than copying private chat content. Keep the fallback until the review passes and the owner approves retirement.

## Open choices

Which client versions and platforms must pass at cutover? Which workloads and performance limits define success?
