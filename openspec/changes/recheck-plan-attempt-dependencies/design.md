## Current behavior

The [authenticated resume route](../../../packages/gateway-rust/src/routes/plan_runs.rs) and tool use [PlanRunStore](../../../packages/gateway-rust/src/services/plan_runs.rs). Resume already checks the owner, halt state, task state, inspection note, retry count and worker. The TypeScript adoption path separately validates ready and interrupted prerequisites. Native resume lacks that check. The dispatcher checks the same run's prerequisite states and captures available task summaries. [Agent execution](../../../packages/gateway-rust/src/services/plan_worker/agent.rs) bounds and cleans those summaries before constructing the worker input.

## Decisions

1. Check direct dependency states in the existing resume transaction before any decision is written. Return the existing conflict result without modifying the inspection, pause or queue. Do not prohibit a fail decision. Keep adoption validation and authorization precedence.
2. At existing worker admission checks, retain the current authority test first. Reuse the same-run dependency selection and compare task IDs and available summaries to the claimed inputs. Tasks without prerequisites have no additional database read. Compare the captured inputs before truncation to avoid treating changed material as identical. Preserve compatibility for passed tasks with no summary. Do not copy reports into new storage or disclose them in errors.
3. At settlement repeat the check in the existing immediate transaction. Record a neutral interruption when a dependency changed. Discard the late outcome, prevent automatic retry or downstream release, and preserve the existing current-attempt guard. A fresh owner-approved retry takes a fresh snapshot through the normal dispatcher. A stopped or superseded attempt stays stopped.

## Boundaries

These checks use the frozen direct edges already in each task. A summary comparison does not establish that an external artifact is still correct. Existing verification gates remain required. Running external effects cannot be undone. Team room assignments lack the Plan Run graph and are outside this change.

## Verification

Use the store's migrated in-memory database fixture and real claim, interruption, resume, admission and settlement calls. Change prerequisite rows between calls to exercise stale work deterministically. Compare owner views and history before and after denied retries. Check an unchanged dependency, a changed summary, interrupted and absent rows, an explicit fail, independent progress, owner denial and restored eligibility. In an isolated gateway binary, seed a paused native run with a prior interrupted attempt and an unpassed prerequisite. Compare the owner's run and attempt history around the denied requests. Restore the prerequisite and observe a new attempt through the same HTTP route with a worker-free fixture.
