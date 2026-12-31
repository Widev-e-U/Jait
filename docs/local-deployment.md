# Verified local deployment

For Rust local deployments (no Bun required), run `./scripts/deploy-rust.sh` or
`node packages/gateway-rust/run.mjs deploy`. For TypeScript local deployments,
use `bun run deploy:local --ts` (or `bun run deploy:local` when on TypeScript).
Public releases continue to use `node scripts/release.mjs --bump patch`.
Local deployment does not bump package versions, write a changelog, commit the
checkout, push, publish npm packages, or wait for Windows/Android release builds.
It records a local build ID, original commit and source fingerprint instead.

With Rust running on Linux, use `./scripts/deploy-rust.sh --restart-rust`.
Local Rust deployments default to debug for faster rebuilds. Set `JAIT_RUST_BUILD_PROFILE=release` for an optimized binary. Both profiles force `CARGO_INCREMENTAL=1` even if your shell disables it. Each profile warms its own cache.

Concurrent Rust deploy commands in one checkout can share a run. The deployer
takes its snapshot and prepares web assets while earlier Rust builds finish.
Only the Cargo build requests a slot for deployment. On Linux with Python 3,
deployments and ordinary jobs alternate when both are waiting. Each group
runs in arrival order. A running command keeps its slot until it releases it.
Use `node packages/gateway-rust/run.mjs queue` to see the current jobs.
Requests with matching options and build settings can join until that snapshot
starts. Later callers compare the checkout with the snapshot. A match shares
the running build. Changed callers wait and can share the next snapshot of the
checkout, including edits made while waiting. Different targets, test settings,
or build profiles run separately. A completed run is never reused.

Each participating command reports its result in its own terminal. For a live
restart, the command waits for activation and checks the build ID and outcome.
Look for the shared run directory under `.jait/artifacts/local-deploy/runs/`.
It contains `deployment.json` and, for completed activations, `activation.json`.
Stopping a waiting command leaves the original command running.

Linked Git worktrees share Cargo intermediates in the main checkout’s
`.jait/artifacts/local-deploy/cargo-build`. Each worktree keeps its own output
binary. The build queue still serializes heavy gateway builds. By default the
deploy script leaves one CPU free, reserves 7 GiB for the gateway and allows
one worker per remaining GiB, with a minimum of one and a maximum of eight.
Set `CARGO_BUILD_JOBS` to override the worker count.

The first deployment records file hashes, modes and timestamps in
`cargo-inputs.json` beside `cargo-build`. Later deployments restore timestamps
for unchanged files, even in a new linked checkout. Cargo decides which
packages and dependents to rebuild. A web-only edit can reuse the Rust binary.
Changes to compiler settings, profiles, symlinks or embedded assets can trigger
more work. Removing the history or cache makes the next build slower.
Only one linked deployment can prepare and build at a time. If another is
busy, retry after staging finishes. Verification still runs on every deploy.

The build runs online. A detached activation stops the gateway briefly for
the isolated Rust health check, then activates the verified build. If the
check fails before publication, the previous service starts again. After
publication, the existing TypeScript emergency recovery policy applies.
Prepare-only and staging operations still require the Rust slot to be free.

```bash
# Rust local deployment (Bun-free: uses only Node, Cargo and systemd)
./scripts/deploy-rust.sh                    # build, verify, canary and activate the Rust gateway
node packages/gateway-rust/run.mjs deploy   # equivalent entry point via the Rust runner
./scripts/deploy-rust.sh --plan             # show the Rust deployment stages; no build or restart
./scripts/deploy-rust.sh --prepare          # build, verify, canary and stage without restarting
./scripts/deploy-rust.sh --keep-active      # deploy updated Rust binary + supervisor without changing active TS/Rust target
./scripts/deploy-rust.sh --stage-rust       # publish a verified Rust backend for the next switch, with no restart
./scripts/deploy-rust.sh --rebuild-web      # force pure-Node Vite web UI rebuild
./scripts/deploy-rust.sh --tests            # include Rust fmt, clippy, unit tests, contract suite and workflow tests

# TypeScript local deployment
bun run deploy:local --plan     # show the mandatory stages; no install or restart
bun run deploy:local --prepare  # build, verify and stage; leave the service running
bun run deploy:local            # verify, stage and activate locally (dispatches to Bun-free Rust deploy if active)
bun run deploy:local --ts       # explicitly deploy only the TypeScript gateway
bun run deploy:local --tests   # include unit, workflow, browser-tool and full Rust checks
bun run deploy:local --e2e     # explicitly include Chromium E2E and UI fixture suites
bun run deploy:local --skip-e2e # compatibility flag; same as the default
bun run deploy:local --fresh    # compatibility flag; selected gates always rerun
```

Rust local deployment (`./scripts/deploy-rust.sh` -> `scripts/local-deploy-rust.mjs`)
never invokes Bun: it snapshots the checkout, clones the verified JS/web fallback
runtime without Bun (rebuilding `apps/web` with pure Node + Vite whenever frontend
sources change or `--rebuild-web` is passed), compiles the native `jait-gateway`
binary with Cargo, runs Bun-free Node/Cargo verification gates, checks staged files
without executing the TypeScript gateway, runs an isolated Rust health check,
updates `90-jait-local.conf` to point the switch
supervisor at the newly built Rust binary, verifies `/health` and the live service,
and recovers on TypeScript if activation fails.

A full Rust deployment always rebuilds terminal chat and the outbound node
client from the frozen source, even when it reuses the web app. It uses
the existing Vite toolchain and checks both entry points with temporary
local state before activation. A failed build or check leaves the service
running on its previous release. See `terminal-clients.log` in the run
directory. This updates the local runtime only. Paired computers keep
their installed clients.

Once this switcher is installed with a regular local deployment, `--stage-rust`
verifies the Rust backend with the installed web assets and publishes it without
restarting the running gateway. The [switch page](/_jait/gateway) shows the
TypeScript and Rust package versions, local build fingerprints and build times
when available. It refreshes release information while open. A verified Rust
build marked **Update ready** starts the next time you switch to Rust. A regular
local deployment installs updates to the switcher or shared web client.

Only the latest verified Rust build can start. Install this policy with a full
Rust deployment. A prepare-only build is never eligible. The switcher checks
the selection against the publication records in `.rust-publications` and
verifies the binary checksum before starting it. The service binary path
enables switching but cannot select a fallback. A TypeScript launcher update
preserves the Rust settings. If the selection is lost or damaged, stay on
TypeScript and run a full Rust deployment again.

Local builds can share a package version. After the health check, the detached
controller checks the running launcher, configured Rust paths and active
backend against the expected build. Successful activations record these paths
under `verifiedGateway` in `activation.json`. A failed Rust activation restores
the previous launcher on TypeScript. During the first upgrade, recovery disables
the legacy switcher until a new full Rust deployment succeeds.

When switching to Rust, offline history import can transfer an interrupted
owner request with an explicit provider and model. The saved turn ID must
match the latest request. A shutdown checkpoint distinguishes provider
teardown from a completed turn or explicit stop. Recovery uses supervised
permissions and keeps the existing retry count. Persona, automatically routed
and background requests stay with TypeScript. On return, TypeScript retires
an old marker if the owner has since submitted a newer Rust request.

Every deployment requires the production build, release/artifact guards, workspace
typechecking and lint. Unit, workflow/deployment, browser-tool and Rust migration/contract
tests are skipped by default; explicitly include them with `--tests`. Chromium E2E
and UI fixture suites remain independently opt-in with `--e2e`. Use both flags for
all suites. Browser test runtimes are prepared only for selected suites.
The opted-in Rust gate runs formatting, Clippy, native library tests and the
complete contract suite once. Public releases have their own checks. The release script runs Rust library tests, client and shared suites, workflow and deployment tests, and a real Chromium check before changing versions. Historical comparisons are separate. `--skip-checks` still requires the release tests. A dry run only previews the release.

The plan records `skipTests` and `skipE2e`; proof lists only selected checks that
passed. Activation requires exactly the evidence selected by that plan. Old plans
without `skipTests` continue to require tests. Source/build binding, canary, health
checks and rollback remain required. `--skip-e2e` remains a compatibility flag;
combining it with `--e2e` is rejected. Existing opt-in lab/hardware matrices retain
their configuration. A skipped suite provides no passing test evidence.

Selected checks always run fresh on every attempt; there is no verification-pass
reuse. `--fresh` remains accepted for compatibility and is now a no-op: compiler
caches in the verification cache are retained, but no gate result is reused.
The frozen source/build fingerprint is recomputed before and after the gates;
any drift during verification blocks proof. Abrupt termination loses that
attempt's progress.

Release/artifact guards, dependency installation, production builds,
package validation, canary, health and rollback checks run on every attempt.
Selected workflow/deployment, browser-tool and E2E/UI checks always run when opted in.

Local deployment avoids public-release work and duplicate web builds. The
JavaScript launcher runs the selected gates sequentially in the mandatory order
recorded in `plan.json`; the first failing gate stops the deployment. Browser
gates stay serialized to bound memory use. The E2E gate runs two Playwright shards concurrently,
each with one worker, its own gateway, fresh database/state, frontend, ports and
Vite dependency cache.
The UI fixture gate explicitly uses two workers and only a frontend. Per-invocation
reports and traces are isolated under `.jait/artifacts/playwright-shards/run-*/shard-*/`;
`summary.json` records every shard result and elapsed time. A failing shard cancels
and drains its sibling; all shards must pass. No tests or retries are removed.
For a manual comparison, run `node tests/e2e/scripts/run-isolated.mjs --shards=2 bun run test:e2e`
and compare with `--shards=1` under the same bounded 6/8 GiB memory budget. Proof
entries follow the mandatory gate order.

When `--tests` is included, the Rust migration/contract gate runs through
`tests/contract/run.mjs` exactly as the other opted-in suites do; it is not part of
a default local deploy, and local deploys never build the Rust deploy controller.
Dependency/browser caches in the verification cache survive between runs.
Snapshot timestamps are retained only when file bytes and permissions match the
previous snapshot; changed bytes receive fresh timestamps even if the checkout's
timestamp was backdated. Redirected symlinks invalidate those timestamps.
Tests themselves run each time.
The first run may be slower because it provisions browser binaries. Gates run
under the launcher's temporary 6 GiB throttle / 8 GiB cap, rather than the
terminal's normal 1.5/2 GiB limits; worker counts inside opted-in suites are set
by their own runners.
Non-browser gates have a 30-minute deadline. Browser gates have a one-hour deadline
because the complete E2E suite has measured above 30 minutes before sharding; every
configured test remains mandatory. The complete preparation has a two-hour cap.
Progress names and log paths remain visible while commands run.

The pipeline freezes tracked and non-ignored files, including uncommitted edits
and deletions, while respecting nested ignore files. A separate synthetic git
repository shadows the parent checkout so test git operations cannot reach its
history. It checks for edits during capture and for source/build drift during
verification. It never builds the moving checkout directly. Test state and all
reports are project-local. The exact tested workspace and dependencies become
an immutable runtime directory; there is no second dependency resolution or
rebuild after tests pass. Compiler/test caches stay outside that runtime.

The staged package must pass module loading and an isolated-state canary health
check before activation. The `jait-gateway.service` must already be running;
its executable, port and CLI arguments are captured and preserved. A dedicated
systemd controller survives the restart and changes only
`~/.config/systemd/user/jait-gateway.service.d/90-jait-local.conf`. The npm
installation and other service overrides remain available. Failed restart/health
checks restore the previous local override (or remove the newly created one),
then restart and health-check the previous installation. This rollback restores
the launch configuration; it does not reverse application database migrations.

Logs and source/build proof are under
`.jait/artifacts/local-deploy/runs/<run>/`. `plan.json` records the build ID,
source provenance and every passing gate. `activation.json` is the final result;
starting a controller is not itself a successful deployment. Failed validation
writes `failure.json`. Runtime trees stay under
`.jait/artifacts/local-deploy/releases/<build-id>/`; the [runtime history policy](#runtime-history) protects active installations and immediate rollback targets.

Rust rollback and restore are disabled. The following command is only for
standalone TypeScript installations without a managed Rust gateway.

```bash
bun run deploy:local --rollback /absolute/project/.jait/artifacts/local-deploy/runs/<run>/plan.json
```

Rollback uses a separate controller and writes `rollback-result.json`. It refuses
a stale plan when a newer override is active. Public version numbers remain the
release version; use the local build ID and source hash in `plan.json` to identify
unpublished code. A later public release is still a separate, explicit action.

Concurrent deployments are rejected by `.jait/artifacts/local-deploy/lock/`.
`owner.json` records the initiating PID/time. If a machine crash leaves a stale
lock, inspect that PID and the run's result before removing the lock. Failure
never creates a reusable passing certificate.

The TypeScript deployment launcher is JavaScript (`scripts/local-deploy.mjs`) for the whole pipeline:
source snapshotting, dependency installation, production build, the ordered gate
list with subprocess deadlines/cancellation, source/build fingerprint, exact
verification proof, package validation, the isolated canary, service argument
quoting, service identity recheck, restart, loopback health checks, and rollback.
TypeScript-only deploys do not build a Rust binary. The Rust
implementation of the same policy in
`packages/gateway-rust/src/execution/local_deploy.rs` is retained for differential
contract tests, but production local deploys do not use it. Activation is handed
to a transient systemd unit running `scripts/local-deploy.mjs --activate` from
the staged runtime, so a gateway restart cannot terminate its controller.

Regression checks:

```bash
bun run test:local-deploy
node --test packages/gateway-rust/tooling/parallel-contracts.test.mjs
node tests/contract/run.mjs test --test local_deploy_pipeline --test local_deploy_host
```

Node tests cover the JavaScript launcher, snapshot, proof rejection, and
activation/rollback adapters. Rust tests exercise the retained native
implementation and compare its policy, hashes, service quoting, and
failure/rollback sequences with the JavaScript controller. Host tests invoke the
native executable with fake build engines/systemd, real files and loopback health
servers without invoking a local deployment; they cover proof rejection,
cancellation, process failures, signal-resistant descendants, changed builds and
backup/restore. Contract-runner tests exercise the three-worker bound, complete
discovery, failure, cancellation and signal-resistant descendant cleanup without
invoking deployment. These checks do not restart a real service. Both Rust
targets are mandatory supplementary checks in the full migration gate; they add
no component credit to the migration inventory.

To return to the normally installed public package after using local builds,
remove only this pipeline's override and reload/restart the service:

```bash
rm ~/.config/systemd/user/jait-gateway.service.d/90-jait-local.conf
systemctl --user daemon-reload
systemctl --user restart jait-gateway.service
```

An npm install alone does not change an active local override. Keep public
publishing and local activation as explicit separate actions.

## Runtime history

The project disk janitor keeps the five newest successful local runtimes, the
systemd configuration on disk and in memory, runtimes used by live processes,
and the immediate rollback targets of protected builds. It leaves unverified
and pending builds alone. A `.keep` in a run or runtime pins it.
Only four package placeholder paths in the Bun store are exempt, listed in
`PACKAGE_PLACEHOLDERS` in `scripts/artifact-retention.py`. Cleanup skips
busy deployments and requires systemd inspection and the deployment lock before
deleting a runtime. Only successful runtimes inactive for at least seven days
(or longer if the configured retention period is longer) are eligible.

Run logs, plans and rollback records remain as evidence. Older chains of
successive rollbacks may end at a retired runtime. Pin any older builds you
need to keep available before the next cleanup.
