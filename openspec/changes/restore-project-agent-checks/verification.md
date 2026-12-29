# Project review verification

The intended result is one decision for a relevant change, with no automatic restart of stopped work. The local gateway and its saved agents were excluded from testing.

## Checks completed in isolation

- Strict OpenSpec validation and Rust formatting passed for the change.
- The TypeScript migration and Rust inventory match. In-memory migration checks covered an upgrade through migration 102, removal and reapplication of the added table, the due-time index, defaults, uniqueness and cascading deletion.
- Executing the queue queries from [reviews.rs](../../../packages/gateway-rust/src/services/persona_self_check/reviews.rs) in SQLite confirmed owner, revision, pause and halt filters. A new signal replaced a future timer. An old retry could not overwrite it. Deferring a busy agent preserved the retry count. Three decision failures returned the review to periodic processing. The query plan used the due-time index.
- Reassignment SQL was checked in memory against migration 102. Only the matching owner, room, agent and revision lost their timer. The new owner became due once, a late retry affected no row, another person's timer survived and rolling back restored the original state. A Rust regression also exercises the room update through the team service.
- All 163 TypeScript tests passed across the in-memory database onboarding, personal checks, team chat and stopped-thread suites. These exercise the existing TypeScript behavior.
- Running the Rust guard queries on an in-memory database with the project test fixtures confirmed that active work and recovery remain busy, while ended threads with historical blocks do not. The assignment query excluded private details, other owners, work before a goal boundary and self-checks. It selected the newer assignment after a stop.
- The migration checker now reads the plan from the database crate. `node packages/gateway-rust/tooling/extract-migrations.mjs --check` matched all 102 definitions.

## Repository coverage audit

The audit no longer flags the reviewed migration source. Its mapping remains pending. The repository-wide check still failed on other changed files and two unlisted worker skills files. Updating unrelated mappings would remove prior verification records, so they were left intact. The local audit log is `.jait/artifacts/agent-checks-01a2c076/coverage-reviewed.log`.

The separate `bun run test:gateway:reviews` check found one stale review for the `resource.worker-changed` notification in `packages/gateway-rust/tests/binary_node_credentials.rs`. The output is in `.jait/artifacts/agent-checks-01a2c076/review-records.log`. No review or coverage credit was changed.

## Rust tests

The [scheduler tests](../../../packages/gateway-rust/src/services/persona_self_check/reviews.rs) cover timers and competing events. The [project checks](../../../packages/gateway-rust/src/services/persona_self_check/project.rs) cover scoped evidence and provider admission. The [coordination tests](../../../packages/gateway-rust/src/routes/team_coordination.rs) cover assignment settlement and the interaction with ordinary team delivery. The [binary tests](../../../packages/gateway-rust/tests/profiles/project_check.rs) use a disposable database and local stand-ins for the decision service and execution provider.

The first build stopped before executing tests because the shared checkout was missing a browser module. The module later appeared in the checkout. The next attempt timed out after 900 seconds waiting for the Rust build queue (exit 75). The lock belonged to a separate frozen-source build of `binary_thread_turns`. No scheduler tests ran in either attempt.

A separate compile check exposed SQLite type mismatches on unsigned goal revisions and row counts. The current source uses checked signed revisions for SQLite parameters and signed counts in the tests. The next focused run (`run-puqdt6`) also timed out in the queue after 900 seconds (exit 75). The build holding the lock was an isolated compile of `binary_tool_policy` and `binary_email_refresh`. It used a separate source tree. No project review tests ran.

A separate compiler check of the working tree (`run-Au1XjN`, `check -p jait-gateway --tests`) passed after the revision fixes. This confirms compilation only.

The combined command (`run-S1v934`) timed out after 900 seconds waiting for the build queue. A gateway library test run (`run-kEZ28A`) and a separate build of `binary_node_credentials` (`run-Si6cXA`) occupied that interval. No tests ran in the timed-out command. The source checksums still matched.

I reused the unit test executable that Cargo produced in this checkout during `run-kEZ28A`. I checked its dependency list and build times against the affected Rust modules, checked the test names, and ran a copy with the same checksum in a disposable directory. All 43 selected tests passed, including reassignment during a pending review, a newer event during a decision, recovery after recreating the runner, stopped work, historical blocks, ordinary delivery priority and tool limits. All seven tracked source checksums matched before and after the tests. The evidence is in `.jait/artifacts/agent-checks-01a2c076/review-unit.log`, `lib-tested.sha256` and `review-inputs.sha256`.

Strict validation passed again after updating the task list. The result is in `.jait/artifacts/agent-checks-01a2c076/review-spec.log`.

The integration run targets six cases across `binary_profiles_and_services`, `binary_boot_services` and `binary_thread_routes`. It checks one supervised project run after a historical block, one timed follow-up without a Thread, active direct chats, manual checks, private responsibilities and handoff limits. The log is `.jait/artifacts/agent-checks-01a2c076/review-integration.log`. The combined Cargo run (`run-e8n6H9`) exited 75 after 900 seconds waiting for the build queue. It ran no tests. A separate seven-suite matrix build held the queue, including the floorplan, WebSocket and thread route suites. The recorded wait was 07:58:49 to 08:13:49 UTC on December 29. The lock holder was still active after the timeout. All 13 tracked checksums matched.

An independent offline run (`matrix-batch-mdmrbzrx`) passed the private responsibility webhook test and private team replies test. The 13 files in the two source checksum lists matched that build's recorded inputs. The offline run did not include the new project test suite.

### Six offline integration cases passed

I used the recorded gateway and the boot and thread test executables from `matrix-batch-mdmrbzrx`. The copies matched their recorded checksums. For the other three tests, I compiled an unchanged copy of the profiles test client separately. The cached test dependencies required stable Rust 1.98.0. The first compilation with nightly stopped on incompatible libraries before any tests ran. The gateway itself was unchanged.

I ran the six named cases individually against the same executable in network-isolated, read-only containers with disposable data and simulated providers. Each case reported one pass and zero failures. The tests confirmed a single supervised project run after a historical block, a saved follow-up without immediate execution, deferral during an active direct chat, manual check behavior, private responsibility restrictions and handoff permission enforcement. The executables and the 13 tracked files plus the additional profiles test module matched after the run. This verifies those cases independently of the timed-out Cargo command. It does not certify the full checkout or a release.

The script, output and individual logs are in `.jait/artifacts/agent-checks-01a2c076/` as `run-six.py`, `review-offline.log` and `offline-24369c91d150/`. The last directory contains `results.json` with hashes and case results.

## Activation

I tested persistence across two process restarts in a network-isolated container using the gateway executable from that offline build. I verified the executable against the build report and used a disposable database, two synthetic profiles and a local decision service. The first restart processed the due review once, scheduled its next check an hour later and left the paused profile untouched. After enabling the second test profile with the test process stopped, the next restart processed only that profile. The earlier timer and its token remained unchanged. Neither review created an execution Thread.

The first version of the test relied on file notifications and missed a committed write. The test passed after I changed it to read committed SQLite rows directly. No gateway code changed for this retry. The fixture and log are in `.jait/artifacts/agent-checks-01a2c076/` as `run-restart-fixture.py`, `restart-fixture.mjs` and `restart-fixture.log`.

I also checked startup with an active milestone, no pending timer and an earlier interrupted assignment whose delivery still said “blocked”. An offline gateway made one decision and a simulated provider completed one supervised run in the assigned Git worktree. The original Thread and delivery retained their status. Neither prompt contained the private test message or the delivery error. The fixture and log are `run-work-fixture.py`, `work-fixture.mjs` and `work-fixture.log` in the same folder. Strict validation after the restart test passed in `review-startup-spec.log`.

The deployment plan and three isolated tests of the deployment controller passed. The tests used callback stand-ins to verify refusal on failed checks or changed sources, the stop/check/activate sequence and service restoration after a failed health check. They made no live service changes.

The [deployment controller](../../../scripts/local-deploy-rust.mjs) requires exclusive access for the Rust health check. With the managed Rust gateway already running, preparing or staging a verified release requires a restart. [Startup](../../../packages/gateway-rust/src/runtime/application.rs) immediately schedules a check of saved agents. The live gateway was left running with existing profiles and settings. There was no deployment or live activation test.
