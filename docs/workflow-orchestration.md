# Plan orchestration (dependency-ordered runs)

The TypeScript gateway runs approved plans as dependency-ordered workflow runs. Each task runs as a real agent worker (the in-process Jait worker, an ACP coding agent or a saved agent), or as a check-only task. Writing tasks work in isolated git worktrees, and their verified changes are integrated into a run-specific branch for review. Nothing is pushed, and nothing reaches the user's branch until the owner applies the finished run.

The engine is general-purpose. It has no built-in knowledge of Rust, TypeScript or any migration workflow. A workflow is an approved plan with tasks, dependencies, resource claims and gates.

## Executable example

Run the no-model example with:

```sh
bun run vitest run packages/gateway/src/services/orchestration/orchestrator-workspace.test.ts -t "runs analysis, two parallel writers, and a verified join"
```

It analyzes a fixture repository, runs two independent writers concurrently, verifies their artifacts (and one command gate), then runs a join task against the integrated results. It uses real Git worktrees and the workflow scheduler, with a scripted worker and a stand-in for the consent-aware executor. It makes no paid model calls and does not exercise consent prompts or a deployed gateway. Scratch repositories are created under `.jait/artifacts` and removed after the test.

## TypeScript-to-Rust plan template

Use this payload with `plan.create` in a repository containing `src/parser.ts`, `src/formatter.ts` and a Rust crate under `rust/`. Adapt the paths and test command to your repository. The example assumes the crate already exposes both modules and has parity tests under `rust/tests`. Review the task scopes and command before approving the draft in the Plan view, then start a run with two workers.

```json
{
  "title": "Port parser and formatter to Rust",
  "tasks": [
    {
      "id": "analyze",
      "title": "Summarize existing behavior and test coverage",
      "description": "Read the TypeScript modules and existing parity tests. Record the observable behavior and uncovered cases in the report for both writers.",
      "resources": { "reads": ["src/parser.ts", "src/formatter.ts", "rust/tests"] },
      "verification": [{ "id": "tests", "label": "Parity fixture exists", "check": { "kind": "artifact", "path": "rust/tests/parity.rs" } }]
    },
    {
      "id": "parser",
      "title": "Port the parser",
      "description": "Use the analysis report to port src/parser.ts to rust/src/parser.rs while preserving its observable behavior.",
      "dependsOn": ["analyze"],
      "resources": { "reads": ["src/parser.ts"], "writes": ["rust/src/parser.rs"], "protects": ["rust/tests", "rust/Cargo.toml"] },
      "verification": [{ "id": "parser-file", "label": "Rust parser exists", "check": { "kind": "artifact", "path": "rust/src/parser.rs" } }]
    },
    {
      "id": "formatter",
      "title": "Port the formatter",
      "description": "Use the analysis report to port src/formatter.ts to rust/src/formatter.rs while preserving its observable behavior.",
      "dependsOn": ["analyze"],
      "resources": { "reads": ["src/formatter.ts"], "writes": ["rust/src/formatter.rs"], "protects": ["rust/tests", "rust/Cargo.toml"] },
      "verification": [{ "id": "formatter-file", "label": "Rust formatter exists", "check": { "kind": "artifact", "path": "rust/src/formatter.rs" } }]
    },
    {
      "id": "verify",
      "title": "Verify the integrated ports",
      "description": "Review both reports and the integrated files. Summarize the combined result and any remaining gaps.",
      "dependsOn": ["parser", "formatter"],
      "resources": { "reads": ["rust"] },
      "verification": [{ "id": "parity", "label": "Rust parity tests", "check": { "kind": "command", "command": "cargo test --locked --manifest-path rust/Cargo.toml" } }]
    }
  ]
}
```

The last task runs the parity check against the combined work on the run's review branch. Review that branch and the gate result before incorporating the port into your own branch.

## Components

| Module (`packages/gateway/src/services/orchestration/`) | Role |
| --- | --- |
| `dag.ts` | Plan validation: ids, duplicates, dependencies, cycles, resource claims, gates, approval. Deterministic, no LLM. |
| `state-machine.ts` | Task transitions and run status derivation. |
| `scheduler.ts`, `resources.ts` | Bounded dispatch, resource-claim conflicts and protected-path matching. |
| `orchestrator.ts` | `OrchestrationService`: create, dispatch, attempts, gates, integration, resume, retry, cancel, halt, restart recovery. |
| `executor.ts` | Prompt and report contract. `SubAgentTaskExecutor` runs one attempt through an injected runner. |
| `in-process-worker.ts`, `in-process-agent.ts` | Real worker: the owner's in-process Jait provider through `agent.spawn`, with the tools the plan grants. `in-process-agent.ts` is the shared turn runner (workers and review gates), including the stop fence. |
| `agent-resolver.ts` | Resolves a saved agent (Agents page) into the worker snapshot a run stores. |
| `review-verifier.ts` | Review gates: a read-only in-process reviewer that answers pass or fail. |
| `json-schema-lite.ts` | The JSON Schema subset for `json` gates. |
| `provider-quota.ts` | Quota-aware dispatch from the provider accounts' usage windows. |
| `templates.ts` | The built-in plan templates. |
| `acp-worker.ts` | ACP coding-agent worker: one supervised turn of an ACP provider in the task's worktree, with each approval on the workflow's consent path. |
| `worker-router.ts` | Picks the runner from the task's `worker` kind. A kind whose runner is not bound fails closed. |
| `workflow-tool-guard.ts` | Deterministic check of each worker tool call against its workspace and claims, before consent. |
| `workspace.ts` | Git worktrees for the run: integration branch, task branches, scope check, commit, sync and integration merge. Reuses `GitService.createWorktree` and `gitExecArgs`. |
| `command-verifier.ts` | Gate runners. Command gates use the consent-aware executor. `createWorkflowVerifier` dispatches artifact and command gates. |
| `artifact-verifier.ts` | File gates (`artifact`, `content`, `json`). Paths must resolve inside the workspace (or the repository root when there is none). |
| `agent-report.ts` | Report validation, redaction and bounds. |
| `store.ts` | Transactional, fenced persistence (compare-and-set on the attempt id). |
| `routes/plan-runs.ts` | HTTP surface. |
| `tools/plan-run-tools.ts` | Chat tools `plan.run.*` over the same service as the HTTP surface. |

## Inventory and decisions

What JAIT already had when this work started, and what was decided about it.

| Existing | Decision |
| --- | --- |
| `PlanTask.dependsOn`, `automation_plans` | Kept as the plan definition. Execution settings (`resources`, `verification`, limits) extend `PlanTask`, and plans are edited as before. No second plan model. |
| `agent.spawn` in-process sub-agents | Reused as the worker path. `agent.spawn` gained one optional executor hook that only workflow workers pass, so ordinary chats and sub-agents behave as before. The worker's sub-agent id is stored on the attempt. |
| ACP coding agents (Codex, Claude Code) | Bound as an optional worker for tasks that declare `worker: { kind: "acp", providerId }`. It reuses `runAcpSpecialistTurn`, the same prompt, report contract and gates. See [ACP workers](#acp-workers). |
| `GitService.createWorktree`, `gitExecArgs` | Reused for task and integration worktrees. No new git layer, and no push, merge into `main` or destructive command. |
| Consent executor, tool profiles, audit | Every worker tool call and every command gate goes through it. Workflow requests never run in full-access mode. |
| `AgentControlService` halt | Honored at dispatch and for running attempts. Un-halting restarts nothing. |
| SQLite migration 79 | Holds the run, task and attempt tables. No further migration, because the Rust gateway's reviewed contract corpus pins 79. |
| Code graph | The scheduler does not need it: explicit tasks and dependencies work without it. Workers may read it (`codegraph.query`, `codegraph.path`) when the plan grants those tools, and a plan author may use it to draft tasks. |
| Saved agents (`agent.profiles`) | A task may name one as its worker. The run stores a snapshot of the agent. |
| Provider accounts' usage windows | Read by dispatch, so a task waits while its provider is out of quota. |
| Tool parallelism in `agent-loop.ts` | Untouched. Workflows have their own resource-aware scheduler, so ordinary chats cannot regress. |

Missing, and built here: dependency-ordered runs, bounded resource-aware dispatch, validated agent reports, deterministic gates before advancement, scoped worktrees with reviewable integration, restart recovery that never re-runs blind, and owner-scoped HTTP and chat controls.

Risks that shaped the design: a worktree isolates git state but is not a sandbox, so consent and path checks still apply; the Rust migration pins migration 79 and the reviewed tool profiles, so neither was changed here and nothing in this work claims that migration is done; and two gateway processes on one database, such as a redeploy canary that inherits the state directory, must not both recover or pause the live owner's runs. The owner lease under [Persistence and recovery](#persistence-and-recovery) prevents that on one host.

## Model

- A **plan** (`automation_plans`) is the definition. Plans are edited as before.
- A **run** (`orchestration_runs`) is one execution. It stores a validated snapshot, so later plan edits never change a run and history is never overwritten.
- Each task has a **task run** row (`orchestration_task_runs`). Each attempt has an **attempt** row (`orchestration_attempts`), kept as history. Attempts record the worker ID, the workspace path, the report, gate outcomes, errors and timestamps.
- `PlanTask.status` (`proposed | approved | running | completed | skipped`) is the human approval state. Execution state is separate.

## Task states

| State | Meaning | Final |
| --- | --- | --- |
| `pending` | Waiting for a dependency to pass | no |
| `ready` | All dependencies passed; waiting for a worker and free resources | no |
| `running` | An attempt holds a worker, its claims and its workspace | no |
| `verifying` | The agent reported `completed`; deterministic gates are running | no |
| `passed` | Every required gate passed and, for writers, the work is integrated | yes |
| `failed` | Attempt budget spent, the agent reported a blocker, or a gate failed | no (operator retry) |
| `blocked` | A dependency failed, is blocked or was cancelled | no |
| `cancelled` | Stopped by the operator | yes |
| `interrupted` | Outcome unknown after restart, halt or timeout, or an integration conflict; held for inspection | no (operator decision) |

Allowed transitions (anything else throws `InvalidTaskTransitionError`):

- `pending` → `ready`, `blocked`, `cancelled`
- `ready` → `running`, `cancelled`
- `running` → `verifying`, `ready`, `failed`, `interrupted`, `cancelled`
- `verifying` → `passed`, `ready`, `failed`, `interrupted`, `cancelled`
- `failed` → `ready` (operator retry, one attempt beyond `maxAttempts`)
- `blocked` → `ready`, `pending`, `cancelled`
- `interrupted` → `ready` (retry after inspection), `failed`, `cancelled`

Run status is derived from task states: any active task → `running`; any `interrupted` → `interrupted`; any `ready`/`pending` → `running`; all `passed` → `passed`; any `failed`/`blocked` → `failed`; otherwise `cancelled`. An operator cancel is sticky.

## Rules that are enforced

- **Only approved tasks run.** A run is refused before anything is persisted if any task is not `approved` (`task_not_approved`).
- **Tasks with resources need an owned gateway-local repository.** A plan with writes or reads, from a repository the owner does not own or that is not gateway-local, is refused at creation (`workspace_required`).
- **Completion is not success.** A valid `completed` report only moves the task to `verifying`.
- **Gates come from the plan.** Agent reports cannot add, change or skip gates, and reports that claim `verified`, `passed`, `state` or `verification` are rejected.
- **Reports are validated.** The report must match the task and attempt id. Unknown fields, bad statuses, unsafe paths and oversized content are rejected. Rejected reports count as failed attempts, never as success.
- **Fenced writes.** Every outcome is a compare-and-set on the current attempt id. A late report from a superseded, halted or cancelled attempt changes nothing.
- **No blind re-runs.** A restart, halt or timeout leaves unknown outcomes `interrupted`. Only an operator decision (`retry` or `fail`, with an inspection note) moves them on. Resume refuses while the stopped executor is still running.
- **Failing gates retry** while the attempt budget lasts. The next attempt receives the previous error and gate outcomes as data.
- **Halts pause.** Halting an owner stops their attempts as `interrupted` and pauses their runs. Un-halting does not restart anything.
- **Fail closed.** Without a verification runner, no gate can pass. Without a consent-aware executor, command gates cannot pass.
- **Protected paths.** A writer cannot create, change or delete anything under its `protects`, even inside its writes. The tool guard refuses the call before consent, and the scope gate catches anything else, such as a file a gate command rewrote. See [Protecting tests](#protecting-tests).

## Verification gates

Gates run in this order before a task can advance:

1. **Scope gate** (writers only, `system:scope`). Every changed path, including task-branch commits, staged changes and untracked files, must fall under the task's declared writes and must not touch a protected path. The assigned task branch is checked and compared against its merge base with the integration branch; the index is checked separately so an unstaged reversion cannot hide a staged change. Otherwise the attempt fails, and the detail lists the paths. Deleted files are listed in the detail either way, so a removal is always visible in the evidence. Changed or deleted files that follow common test conventions are called out as `review test changes: …`, even when the plan did not protect them.
2. **Deterministic plan gates.** Each gate runs in the attempt's workspace:
   - `artifact`: a regular file exists at `path`.
   - `content`: the file at `path` contains every `contains` string, none of the `notContains` strings, matches the regular expression `matches` (at most 500 characters, multiline) and has at least `minBytes` bytes. At most 4 MiB is read.
   - `json`: the file parses as JSON and, with `schema`, satisfies a JSON Schema subset (`type`, `required`, `properties`, `items`, `enum`, `minItems`, `maxItems`, `minLength`, `maxLength`, `minimum`, `maximum`). Any other keyword refuses the plan.
   - `command`: runs through the consent-aware executor (`terminal.run`, `requestedBy: "workflow"`, never full-access). The command comes only from the approved plan snapshot. An agent cannot propose or change it.
3. **Review gates** (`review`). They run only when every required deterministic gate passed; otherwise they are recorded as not run. A read-only in-process reviewer reads the gate's `paths` (or the whole workspace) with `file.read` and `file.list`, gets the task and the worker's validated report as data, and answers `{"verdict":"pass"|"fail","reasons"}`. Anything else fails the gate. A review is a judgement, not a deterministic check: use it for content quality, and keep correctness on deterministic gates. Without `model`, the reviewer uses the owner's selected Jait model; `model` and `backend` pin one.
4. **Integration** (writers only, `system:integration`). Only after all required gates pass, see below. If another writer landed on the integration branch after this task was verified, integration is refused as stale. The task is re-synced with the integration branch and the scope and command gates run again, at most twice. A re-sync conflict, or a task still stale after the second round, is held as `interrupted` for an operator.

A required gate that fails fails the attempt. Optional gates are recorded but do not block. Verification evidence is stored with each attempt.

**Command gates finish or stop, and never guess.** A gate's command runs in the foreground until it finishes or hits the gate's timeout. The result is its own exit code, from the shell's completion marker (OSC 633 `D`). A prompt-looking line is never treated as completion, and a command that yields to the background never passes. A shell without shell integration therefore runs its command to the deadline, and the gate fails.

**Stopping reaches the command.** Cancel, halt, timeout and an abort during the gate all send Ctrl+C. If the command is still running after 2 seconds, its terminal is stopped, which ends the shell and its children. The attempt keeps its worker and claims until the terminal reports its exit, so a late write from a stopped command cannot overlap the next attempt. If the terminal never reports an exit, the worker stays held until a restart, as with any executor that ignores its stop.

**Approvals of a stopped attempt are denied.** A workflow approval still pending when its attempt stops is denied at once and its prompt disappears. Ordinary chat approvals are unchanged.

Command gates can write files too. The scope check runs again at integration, so an unignored file outside the declared writes, or a change a command makes to a protected path, blocks integration and holds the task. Build outputs that git ignores do not count.

**Ignored writes fail the scope gate.** Git cannot integrate a file it ignores, so such work would never reach dependents. The scope gate therefore fails the attempt when an exact declared write, or a file the worker reports changed under its writes, is ignored by git. The detail lists those paths. Unreported ignored files under a directory claim, such as build output, still do not count.

## Check-only tasks and combined verification

A task with `"worker": { "kind": "none" }` runs no agent. Its gates are the whole task. It cannot declare writes. With `resources: { "reads": ["."] }` it runs in the run's integration worktree, so its gates check the combined, integrated work of the tasks it depends on, and its dependents only start once it passes. Each template ends with such a task.

Each writer's own gates also see the combined state: its worktree starts from the integration head, and integration is refused as stale (then re-synced and re-verified) when another writer landed first. So the review branch only receives a writer's work after its gates passed on exactly what the branch will hold.

## Protecting tests

The engine does not know what a test is, so the plan says which paths a writer must leave alone. List them under `resources.protects`, or set `resources.protectTests: true` to add the common conventions (`**/*.test.*`, `**/*.spec.*`, `**/*_test.*`, `**/test_*.*`, `**/__tests__`, `**/tests`, `**/test`, `**/spec`, `**/testdata`, `**/fixtures` and common test-runner configs such as `vitest.config.*`, `jest.config.*`, `pytest.ini` and `conftest.py`):

```json
{
  "id": "fix-parser",
  "resources": { "writes": ["src"], "protects": ["src/**/*.test.ts", "tests"] },
  "verification": [{ "id": "unit", "label": "Unit tests", "check": { "kind": "command", "command": "npm test" } }]
}
```

- An entry is a project-relative path or a glob. `*` and `?` stay inside one path segment, and a `**` segment spans any number of segments. A directory entry protects everything below it. Globs apply to `protects` only; `reads` and `writes` stay literal paths.
- Protected means untouchable: nothing there may be created, changed or deleted. To let a task add new tests, protect the existing files or a narrower pattern instead of the whole directory.
- A plan is refused when `protects` is not a list of at most 50 safe paths or globs, when the task has no write path, or when a plain path covers a whole `writes` entry, because the task could then never write it.
- The scope gate records a bounded list of Git-observed changed paths and deletions, independent of the worker report. The Runs panel displays that evidence under attempts; long lists or details can be truncated, so inspect the worktree or integration diff for the complete changes. This visibility does not detect weakened unprotected tests.
- Three checks enforce it. The prompt names the protected paths. The tool guard refuses a worker's write there before consent is asked. The scope gate fails the attempt when git shows a protected path changed, and integration checks again.
- A violation leaves the writer's worktree as it is. The next attempt stops at those leftover changes (`workspace has changes in protected paths`), so the task ends `failed` until an operator cleans the worktree and retries. The worker may already have committed the change on its own branch, but the scope check blocks its integration.

## Scheduling

- `selectDispatch` starts ready tasks by priority, then definition order. It respects `maxWorkers` per run, a process-wide cap and a per-owner cap. A per-owner, per-provider cap (`perProviderMaxWorkers`, default 2) applies to each task's provider: the owner's in-process Jait provider for in-process tasks (or `jait:<backend>` when the task names its model and backend), and each ACP provider for ACP tasks. A ready task whose provider is at its cap waits and does not hold a slot. Only workflow attempts count, so ordinary chats are not throttled. Check-only tasks use no provider.
- **Quota.** A ready task also waits while every connected provider account of its provider (Settings → provider accounts) reports an exhausted usage window (status `rejected`, or utilization at 100%) that has not reset. The scheduler looks again every minute. A provider without connected accounts or usage data counts as available, so missing data never blocks a run.
- Resource claims: `writes` conflicts with any overlapping `reads` or `writes`. `reads` never conflict with each other. Paths overlap by segment (`src` covers `src/lib.rs`, not `srcx`). `name:<id>` resources match exactly.
- A task without a `resources` field claims the whole project for writing and therefore runs alone. `resources: {}` declares no claims.
- `protects` is a restriction, not a claim. It never conflicts with other tasks, so two tasks can protect the same tests.
- Tasks holding a worker keep their claims until their executor actually settles, even if the stored state says `interrupted`.

## Workspaces and integration

Writing tasks never touch the user's checkout or branch.

- **Run branches.** The integration branch is `jait/wf/<runId>/integration`. It is created from the repository's `HEAD` commit at its first use. Each writing task has its own branch, `jait/wf/<runId>/t-<slug>-<hash>`. The hash keeps task ids that differ only by punctuation apart.
- **Worktrees.** They live under `<state>/worktrees/workflows/<runId>/`, which is inside Jait's managed worktree root. Worktrees are kept after the run so they can be reviewed. 14 days after a run finishes (passed, failed or cancelled), a retention sweep removes its worktrees that hold no uncommitted changes. It runs at startup and every 6 hours. Branches always stay. A worktree with uncommitted or untracked files is kept.
- **Start.** A writing task's worktree starts from the current integration head. A dependent therefore sees its predecessors' integrated changes. An existing worktree (a retry) first checkpoints its in-scope leftovers as a `wip:` commit. Leftovers outside the declared writes fail the attempt. The integration head is then merged into the task branch.
- **Integration.** After the gates pass, the in-scope changes are committed on the task branch. The branch is merged into the integration branch with `--no-ff`. Integrations are serialized per run.
- **Conflicts.** A conflicting merge is aborted, so the integration branch is unchanged. The task becomes `interrupted` with the conflicting files listed, and an operator decides. Conflicts are never resolved with destructive git commands.
- **Reading.** A task with reads but no writes runs against the integration worktree and cannot change it.
- **Not done automatically:** pushing, merging into `main` or the user's branch, deleting branches, deleting worktrees before the retention period.
- A merge left in progress by a crash is aborted before the next operation on that worktree.
- **Apply.** Once a run has finished, the owner can merge its review branch into the repository checkout's current branch (Runs section, `POST /api/plan-runs/:runId/apply` or `plan.run.apply`). The checkout must be on a branch that is not a workflow branch, with no merge in progress and no uncommitted changes to tracked files. The merge is `--no-ff`. A conflict aborts it, so the checkout is left as it was, and the error lists the files. A run that did not pass needs `allowPartial`. Applying an already contained branch changes nothing. Afterwards the run's clean worktrees are removed unless `cleanup` is false.
- **Clean up.** `POST /api/plan-runs/:runId/cleanup` (or `plan.run.cleanup`) removes a finished run's clean worktrees now. With `deleteMergedBranches`, it also deletes task branches whose work is in the review branch, and the review branch once the current branch contains it. A branch that is checked out or holds unmerged work is never deleted.
- **Review status.** `GET /api/plan-runs/:runId/integration` (or `plan.run.integration`) compares the review branch with the current branch: applied or not, commits ahead, changed files (up to 200) and worktrees left.

## Agent execution

- The worker runs through the same sub-agent path as `agent.spawn`. A task may name its model with `"worker": { "kind": "jait", "model": "…", "backend": "…" }`; the backend defaults to the owner's Jait backend. Without a model, the worker uses the owner's selected Jait model, and it refuses to start when the owner's chat provider is not Jait.
- **Tools.** A task lists its worker's tools in `tools`. Without the field, the worker gets the file tools for its access (reads: `file.read`, `file.list`; writes: also `file.write`, `file.patch`; no resources: none). The plan may grant:

  | Tool | Needs | Guard |
  | --- | --- | --- |
  | `file.read`, `file.list`, `file.stat`, `search` | a declared read or write path | `path` (default: the workspace root) must fall under the declared reads or writes |
  | `file.write`, `file.patch` | a declared write path | under the declared writes, outside protected paths |
  | `terminal.run` | a declared write path | runs in the task's own worktree, in the foreground; only `command` and `timeout` are accepted (no `terminalId`, `nodeId`, `elevated`, `sandbox` or background) |
  | `web.search` | nothing | `query`, `provider`, `limit` only |
  | `web.fetch` | nothing | GET over http or https only, no body, no credentials in the URL |
  | `codegraph.query`, `codegraph.path` | the run's repository | read the repository's code graph index |

  Any other tool refuses the plan (`invalid_tools`). ACP and check-only tasks take no tool list.
- The prompt states the task, its access, its tools and its checks, the completed dependencies as data, and the previous failure if this is a repair attempt. It names any protected paths and says that existing tests and checks must not be removed, skipped or weakened to make a check pass. It also states the exact report contract.
- Each tool call is checked deterministically first (`workflow-tool-guard.ts`): it must be a granted tool, its path must resolve inside the workspace without escaping through a symlink and fall under the declared reads or writes, and a write must not touch a protected path. Only then does the call go to the consent-aware executor as a workflow request, which applies the usual approvals. A refused call returns a tool error to the agent.
- **Stopping.** Once an attempt is stopped (cancel, halt, timeout, shutdown), no new tool call of its worker starts. A worker whose model request ignores the stop is abandoned 15 seconds later, but only after its running tool calls have settled, so its slot and claims are released without risk of a late write.
- A worker that cannot start, or is aborted, leaves its outcome unknown, so the attempt becomes `interrupted`.

## Saved agents as workers

A task may name a saved agent from the Agents page: `"worker": { "kind": "agent", "agentId": "…" }`. When the run starts, the agent is resolved for the run's owner and stored as a snapshot (name, role, persona, provider, model and allowed tools), so later profile edits never change the run.

- An agent on the Jait provider runs as an in-process worker on its model. Its tools are the task's tools, narrowed to the profile's allowed tools when it lists any.
- An agent on an ACP provider runs as an ACP worker on its model and needs declared writes, like any ACP task.
- Its role and persona are quoted at the top of the prompt. They never widen the task's access, checks or report contract.
- A missing or paused agent, or one on a provider that cannot carry workflow tasks, refuses the run (`agent_unavailable`).
- Ordinary chat and sub-agents keep their previous behaviour. `agent.spawn` only takes an optional executor, which workflow workers alone pass.

## ACP workers

A task with `"worker": { "kind": "acp", "providerId": "claude-code" }` runs its attempt as one turn of an ACP coding agent, in the task's own worktree. Tasks without `worker` keep the in-process worker.

- The task must declare writes. Its changes then always land in an isolated worktree and pass the scope gate. A task without writes is refused at creation (`invalid_worker`).
- The provider must offer supervised mode. A provider that only offers full access is never started.
- Jait's own MCP tools are not offered to the agent, so the agent's tools are only its own. Each of them that needs approval asks first.
- Each approval is a consent request on the run's workflow session (`workflow:<runId>`), which only the run's owner can answer, in the plan's Runs section or through the consent routes. A refusal reaches the agent. A stopped attempt denies its pending requests at once.
- Only a finished turn is an answer. A timeout, a stop, a failed start or a transport error leaves the outcome unknown, so the attempt is `interrupted`.
- The attempt settles only once the agent's process group is gone. A stop sends SIGTERM to the group, then SIGKILL after 5 seconds if anything survives. The worker and its claims stay held until then, so a stopped agent cannot write into the worktree after its claims were released.
- The attempt records its worker as `acp:<providerId>:<attemptId>`.
- Each ACP provider has its own per-owner concurrency cap, so a coding agent never takes an in-process worker's slot.
- After a restart, an ACP attempt is interrupted like any other. The workflow does not reattach to the agent's session.

## Persistence and recovery

- Migration 79 (`plan_orchestration_runs`) holds `orchestration_runs`, `orchestration_task_runs` and `orchestration_attempts`. No new migration was added, because the Rust gateway's reviewed contract corpus pins migration 79. Workspace identity is deterministic (run id and task id), so the existing `worktree_ref` columns hold the path and git holds the branches.
- After a restart, `recoverAfterRestart` interrupts unfinished attempts and pauses unfinished runs. Nothing re-runs on its own. Operators inspect the task, then retry or fail it.
- **One owner per database.** Only the process holding the owner lease recovers, dispatches, pauses runs and releases claims. The lease is `orchestration.lease.json` beside the database file (`process-lease.ts`). It records the holder's host, pid, a random token and a heartbeat, and it is written atomically. The owner renews the heartbeat every 5 seconds. A lease is free when its holder on this host no longer exists, when the same pid restarts, or when its heartbeat is older than 30 seconds, whichever host the holder runs on. That covers gateways on several hosts sharing the state directory, and a holder that hangs without exiting. An in-memory database has no lease, because no other process can share it.
- **Fencing.** The owner checks the lease file before every dispatch and on every renewal. When the file names another process, it steps down at once: it stops its attempts without recording anything (the new owner recovered them as interrupted, and late results fail the store's compare-and-set) and stands by.
- **Standby.** A gateway that finds a live owner stands by. It still serves reads, but it refuses to create, resume or cancel runs and to recover (HTTP 409 or a failed chat tool result). It retries the lease every 5 seconds. When it takes over, it recovers the previous owner's unfinished work before it dispatches anything, so nothing is re-run blindly. A redeploy canary that shares the state directory is a standby, so its startup and shutdown cannot touch a live owner's runs.
- The owner releases the lease only after its workers settle. A process that exits without closing (a crash, or a `systemctl` restart that ends the process) leaves a lease whose pid is gone, so the next gateway takes it over.
- A worker that was still running at the restart cannot overwrite the recovered state, because its attempt id is no longer current.
- Owners only see their own runs. Cross-owner access returns not found.

## HTTP controls

- `POST /api/plans/:id/runs` starts the approved plan snapshot. Send `{}` for defaults, or `maxWorkers`.
- `GET /api/plan-runs` lists the owner's runs.
- `GET /api/plan-runs/:runId` returns task states, dependencies, the resources each task owns (`reads`, `writes`, `protects`), worker IDs, workspace references and results.
- `GET /api/plan-runs/:runId/tasks/:taskId/attempts` returns the attempt history, with worker IDs, workspace paths, reports and gate outcomes.
- `POST /api/plan-runs/:runId/cancel` cancels the run. Running attempts are signalled, and their late reports are ignored.
- `POST /api/plan-runs/:runId/resume` takes `decisions` for interrupted tasks: `taskId`, `decision` (`retry` or `fail`) and an inspection `note`.
- `GET /api/plan-runs/:runId/integration`, `POST /api/plan-runs/:runId/apply` (`allowPartial`, `cleanup`) and `POST /api/plan-runs/:runId/cleanup` (`deleteMergedBranches`): see [Workspaces and integration](#workspaces-and-integration).
- `GET /api/plan-templates` lists the built-in templates. `POST /api/plan-templates/:id/instantiate` with `{ params }` returns `{ title, tasks }`, validated, with every task `proposed`.
- The run view also carries `workerSessionId` (`workflow:<runId>`, where the workers' consent prompts are raised), `pendingApprovals` (the prompts the workers wait on now), `originSessionId` (the chat that started the run, if any), `integrationBranch`, and for each task `workerLabel` and `tools`.
- **Approvals in the starting chat.** A run started with `plan.run.start` records its chat. Its workers' approval prompts then also appear in that chat (live and in `GET /api/consent/pending/:sessionId`), and the notification links there. Only the run's owner can see or answer them, as before.
- **Web panel.** The plan dialog (`PlanModal`) has a Runs section for the open plan. It starts a run with a worker count, lists the plan's runs, and shows each task's state, dependencies, worker, tools, attempts and last error (with failed gate details), along with the pending approvals, which the owner can approve or refuse. A running run refreshes itself. Cancel is offered while a run is not final. Resume needs a retry or fail choice and a note for each interrupted task, and nothing restarts on a default. A finished run shows its review branch against the current branch, with Apply, Remove clean worktrees and Delete merged branches. The template button next to New plan creates a draft from a built-in template.

## Templates

`templates.ts` ships general-purpose plan shapes. Each fills `{{name}}` placeholders from parameters and is validated like any plan. Its tasks arrive `proposed`, so the owner approves each before a run.

| Template | Tasks |
| --- | --- |
| `code-migration` | analyze (read + search) → port (writes, tests protected, may run tests) → verify (check-only, combined tests) |
| `feature-with-tests` | write tests → implement (tests protected) → verify (check-only) |
| `research-report` | gather sources (web, `json` gate) → draft (`content` and `review` gates) |
| `bug-fix` | regression test → fix (tests protected) → verify (check-only) |
| `docs-update` | update the document (`content` and `review` gates) |

Create one from chat with `plan.create` and `template: { id, params }`, list them with `plan.template.list`, or use the template button in the plan dialog.
- **Standalone task threads respect dependencies.** The plan dialog's ▶ button and `POST /api/plans/:id/tasks/:taskId/start` start a single task as an ordinary thread, which knows nothing about plan order. A task whose dependencies have not all completed is refused (HTTP 409) and the dialog shows `after <ids>` instead of ▶. `POST /api/plans/:id/start` skips such tasks, and the dialog hides "Start all" for a plan with dependencies, so that plan runs through **Run workflow**.

## Chat tools

The same service backs these tools. They are offered only when the HTTP controls are.

| Tool | Purpose |
| --- | --- |
| `plan.run.start` | Start an approved plan. Workers still ask for each tool call, and their prompts also appear in this chat. |
| `plan.run.resume` | Resume an interrupted run with one decision per interrupted task. |
| `plan.run.list`, `plan.run.status`, `plan.run.attempts` | Read runs, tasks, workers, errors and pending approvals. |
| `plan.run.integration` | Compare the review branch with the current branch. |
| `plan.run.apply`, `plan.run.cleanup` | Apply a finished run's review branch; remove its clean worktrees and merged branches. |
| `plan.template.list` | List the built-in templates. |
| `plan.run.cancel` | Stop a run. Stopping is the safe direction. |

`plan.create` (`tools/plan-tools.ts`) lets an agent draft a plan for a repository the caller owns. It defaults to the repository at the chat's project root. The tasks go through `validatePlanGraph` first. An invalid plan saves nothing and returns the issues. A valid one is saved as a draft with every task `proposed`. The input does not accept a task `status`, so the agent cannot approve its own plan. The owner approves the tasks in the plan dialog, and until then `plan.run.start` refuses the plan with `task_not_approved`. The tool is registered with the plan routes, independently of the run controls. It is not in the reviewed profiles either, so creating a plan also asks for consent.

Consent: the read tools (`plan.run.list`, `plan.run.status`, `plan.run.attempts`, `plan.run.integration`, `plan.template.list`) only read what the caller owns, so all three permission profiles (`tool-profiles.ts`) list them with consent `none`. The profiles are pinned by exact membership and order, so the same entries are in the contract vectors (`tests/contract/vectors/sourcereview.json`, cases `profile-minimal`, `profile-coding`, `profile-full`) and in the Rust gateway's `tool-profile-assets.json`. The tools that change state (`plan.run.start`, `plan.run.cancel`, `plan.run.resume`, `plan.run.apply`, `plan.run.cleanup`, `plan.create`) are not in any profile, so the security profile treats every call as dangerous and asks each time.

Every tool is scoped to the calling owner. A refusal from the service comes back as a failed result, not an exception.

## Limits

| Setting | Range | Default |
| --- | --- | --- |
| Tasks per plan | max 200 | — |
| `maxWorkers` per run | 1–8 | 2 |
| `maxAttempts` per task | 1–5 | 2 (plus one operator retry) |
| `timeoutSeconds` per attempt | 1–86400 | 1800 |
| `priority` | −10…10 | 0 |
| Concurrent attempts per owner and provider (each ACP provider counts separately) | service option (`perProviderMaxWorkers`) | 2 |
| Verification gates per task | 1–20 (at least one required) | — |
| Worktree retention after a run finishes | service option (`worktreeRetentionDays`) | 14 days |
| Grace before a stopped in-process worker is abandoned | service option | 15 s |
| Lease heartbeat / stale period | lease option | 5 s / 30 s |
| Protected entries per task | max 50 | — |
| Changed paths per attempt | max 5000 | — |

## Security boundaries

- Owner isolation: runs, repositories, worktrees and saved agents are owner-scoped. A worker never runs in another owner's context.
- Consent: every in-process tool call and every command gate passes through the consent-aware executor. Each approval an ACP agent asks for is a consent request on the same workflow session, through the same consent manager. Irreversible commands always re-ask. Workflow requests never run in full-access mode, and the `scheduler` bypass does not apply to them. Only the run's owner can list, approve and refuse those prompts, through the consent and mobile routes (`ControlAccess.consentSession`). Approve-all is never offered for a worker session, so one approval cannot cover the run's later calls.
- Halt: a global halt blocks new runs and new starts. Running attempts are interrupted, and nothing is integrated after a halt.
- Paths: workers cannot read or write outside their workspace, and the scope gate catches changes that escape their declared writes.
- A worktree is not a sandbox. It isolates git state, not processes. Command gates and worker tools (including a granted `terminal.run`) still run with the gateway's permissions, subject to consent. A command can reach outside its worktree, which is why every command asks unless the owner's profile allows it, and why the scope gate checks what changed.
- Ordinary sub-agents (`agent`, `agent.spawn`) run their tool calls through the same consent-aware executor as the chat that spawned them. Their prompts appear in that chat, and that chat's approvals, approve-all setting, runtime mode and saved-agent restrictions apply. A scheduled job's sub-agents keep the job's unattended rule.

## Remaining limits

These are inherent to the design or to the data available, not missing features:

- **Weakened tests outside the conventions.** `protectTests` and `protects` make tests untouchable, and the scope evidence calls out changed test files by convention. A test that follows none of the conventions and is not listed can still be edited inside a writer's `writes`. The engine cannot tell a weakened test from a fixed one by itself; a `review` gate can be asked to check.
- **Review gates are judgements.** They run only after the deterministic gates pass, read only, and fail closed on any unclear answer, but a model decides them.
- **Quota data.** Dispatch can only hold a provider that reports usage windows through a connected provider account. Backends without usage data (for example a plain OpenAI-compatible endpoint) are limited by the concurrency caps only.
- **Shared state directories.** The lease coordinates hosts through a file beside the database, so the hosts must share that directory. SQLite itself is not safe on most network file systems; sharing one database across hosts remains unsupported, and the lease only keeps two owners from acting at once.
- **Process isolation.** Command gates stop their terminal, ACP workers stop their process group, and in-process workers are fenced and abandoned after a stop. A command a worker or gate started with `terminal.run` that ignores Ctrl+C and outlives its terminal is outside the gateway's control.
- **Code graph freshness.** Code-graph tools read the repository's index, which reflects the checkout it was built from, not the run's integration branch.

## Extension points

- `WorkspaceProvider` (`workspace.ts`) can be swapped for another isolation strategy.
- `VerificationRunner` (`orchestrator.ts`) can take new check kinds without touching the state machine. `createWorkflowVerifier` dispatches file, command and review gates.
- `routeWorkers` (`worker-router.ts`) picks the `SubAgentRunner` per worker kind. A new kind needs a runner that keeps the same report contract, as the ACP runner does.
