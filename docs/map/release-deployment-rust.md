# Release, deployment, and Rust migration

## Public releases

Start with the [release procedure](../releasing.md) and [release script](../../scripts/release.mjs). Version changes affect the changelog, interface manifest, and [publication workflow](../../.github/workflows/release.yml). Preview a proposed bump with the script's `--dry-run` flag.

## Local deployment

Start with the [verified local deployment guide](../local-deployment.md). Use `bun run deploy:local --plan` to see the selected gates and `--prepare` to verify and stage without restarting. For changes to build or activation, follow the guide through the frozen snapshot, proof, canary, health, and rollback stages.

## Rust gateway migration

The TypeScript gateway is the production runtime. Use the [replacement board](../gateway-rust-replacement-board.md) for the cutover dependencies and current readiness decision.

| Question | Source of truth |
| --- | --- |
| Which native component exists, and what TypeScript source does it replace? | [Native component ledger](../../packages/gateway-rust/native-coverage.json) and live source. Use the [Rust README](../../packages/gateway-rust/README.md) for runtime commands and checkpoint evidence. |
| What behavior has contract evidence? | [Contract coverage](../../tests/contract/coverage.json), [source reviews](../../tests/contract/source-reviews.json), and the [coverage claim gate](../gateway-rust-replacement-board.md#coverage-claim-gate). |
| What is required to change production routing? | [Migration guide](../gateway-rust-migration.md) and [replacement gates](../gateway-rust-replacement-board.md#dependency-waves-and-gates). |
| What does a session or capacity change touch? | [Session ownership and concurrency](../gateway-rust-architecture.md#session-ownership-and-concurrency) and [capacity measurement and gates](../gateway-rust-capacity.md). |

Before choosing a port or reporting progress, reconcile the ledger against current source. For changes to client-visible behavior, trace the caller through the live TypeScript implementation and its native contract evidence.

### Local Rust verification

Run a focused suite during implementation and run the complete native gate on
frozen sources when the batch is ready for coverage evidence.

Use `bun run build:gateway:rust` to build the gateway executable. In a local
terminal with a limit of 12 GiB to under 16 GiB, this command defaults to
incremental compilation with at most two jobs. The first build fills the
cache. Keep the toolchain and target directory stable across edits. If you
already use nightly for local checks, you can keep that toolchain for builds:

```bash
RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 bun run build:gateway:rust
```

Use `node packages/gateway-rust/run.mjs build --workspace` for the full build of
the gateway and its utility binaries.

```bash
node packages/gateway-rust/run.mjs check --lib
node packages/gateway-rust/run.mjs test --lib services::calendar::
node packages/gateway-rust/run.mjs test --test binary_calendar_routes
node tests/contract/run.mjs test --test gateway_rust
bun run test:gateway:rust --preflight
node packages/gateway-rust/tooling/api-inventory.mjs --check
python3 packages/gateway-rust/tooling/validate-frozen.py
```

On Linux, `check` and `clippy` can run while tests hold the binary build
queue. The runner must be able to select its own executable compiler guard,
including when the artifact helper has already set it. A custom wrapper
or disabled guard keeps the command on the main queue. Memory-intensive
gateway compilations still run one at a time.

#### Focused Rust batches

Group related edits on one revision before compiling. Keep the toolchain and
job limit stable. A `--lib` filter runs selected tests but still compiles the
gateway's entire unit-test executable. In a 12 GiB terminal this can exceed
the memory threshold with incremental compilation enabled. Leave
`CARGO_INCREMENTAL` unset for this batch to use the runner's memory guard.
To check chat stop handling, restart recovery and thread steering together, run

```bash
RUSTUP_TOOLCHAIN=nightly CARGO_BUILD_JOBS=2 \
  bun run test:gateway:batch --lib stop_and_send --lib chat_stop_withdraws --recovery --steering
```

Each selection is optional. This uses one gateway library invocation for all filters
and one contract invocation for all selected isolated suites. A zero-match filter,
missing exact contract case or nonzero exit fails the batch. Each runner retains
its own warm target and evidence directory.

For repeated Linux migration checks, run `bun run test:gateway:matrix --refresh --group floorplan`.
An unnamed refresh uses `JAIT_RUST_VALIDATION_RUN` when set and otherwise
uses `matrix-local`. An explicit `--refresh NAME` takes precedence. Keep one
name per independent stream across edits, including when switching between
the validator and the matrix runner. A new name starts with an empty compiler
cache. Keep the same toolchain, incremental setting and job count. The lock
stays held from source capture through verification. If busy, wait for the owner.
Use `--frozen NAME` to test an existing snapshot without refreshing its sources.

The batch report's `build.fresh` counts Cargo outputs reused out of
`build.artifacts`. The time in `build.cargo_ms` covers the Cargo runner.
The larger `build.worker_ms` also includes queue admission, input checks and
executable copies. The separate `seconds` field still measures the tests.
Cache reuse gives no review or coverage credit.

To prepare and test separately, prepare a named snapshot once per revision. Reuse
the lane across batches to keep its private build target warm. A lane belongs to
one run at a time. Leave an occupied lane alone. Use the locally installed
`node:24-alpine` Docker image and the existing local Docker socket.

```bash
JAIT_RUST_VALIDATION_RUN=matrix-floorplan python3 -B packages/gateway-rust/tooling/validate-frozen.py --prepare-only
bun run test:gateway:matrix --frozen matrix-floorplan --group floorplan \
  --case binary_floorplan floorplan_build_and_refresh_preserve_nested_index_screens \
  --case binary_ws_remote_ops ws_paired_node_terminal_tool_and_provider_ops_relay_through_the_binary
bun run test:gateway:reviews
```

Use the test names from the revision under review. The Floorplan list covers
the 19 cases from cycle 131 in approximate longest-first order. Combine groups
and extra exact cases to cover every change. The runner removes duplicates,
builds the union of suites once and copies binaries under the shared lock. The
default run combines the six smoke cases with tests for stale comparisons.
Use `bun run test:gateway:matrix --affected --list` to preview those tests and
`bun run test:gateway:matrix --refresh NAME --affected` to run them alone.
Explicit groups and cases include stale comparisons only if you add `--affected`.

For Rust files listed in `tooling/review-scopes.json`, the checker and page
compare named functions and their local dependencies against the reviewed
revision. Generate these fingerprints from the original reviewed bytes only.
Unscoped files retain whole-file checks. The parser builds offline using Cargo.
Snapshot integrity still covers whole files. Passing a batch does not renew
review credit automatically. Check the comparison against the new source
before updating its evidence.

With neither source flag the runner checks the live checkout. Use a named snapshot
for migration evidence. The offline stage runs up to four independent read-only
containers with private writable directories and no network. Use `--workers 1`
to serialize on constrained machines. Release builds can acquire the queue
during this stage. Schedule local deployments between compile batches.

Each run prints the directory under `.jait/artifacts/gateway-rust/matrix-batch-*`
containing input hashes, individual logs and a report. A changed reviewed input,
manifest or executable fails verification. Existing stale reviews can be tested
to collect fresh evidence. The read-only review command exits 1 while any review
is stale and 2 for invalid inputs. Inspect each affected file, collect fresh
reference and native evidence and recheck before applying a reviewed patch.
These commands grant no coverage credit. Retain the inventory and matrix checks,
per-change evidence, serial native review and full validation gates.

#### Focused crate checks

The background command monitor now lives in the execution crate. Run
`node packages/gateway-rust/run.mjs test -p jait-gateway-execution --lib background_command_monitor`
to use its own lock and warm target. The same selection without a filter runs
the whole crate. Broader selections retain shared queue admission.

The gateway workspace keeps `jait-gateway` as the entry point. For changes confined
to an extracted crate, select it explicitly to avoid compiling the gateway:

```bash
node packages/gateway-rust/run.mjs test -p jait-gateway-db --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-evaluation --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-execution --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-providers --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-node-command --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-messenger --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-prompts --lib
node packages/gateway-rust/run.mjs test -p jait-gateway-build-tools --lib
```

Messenger, node command and prompt library tests share a checkout-specific target
and the `library-tests.lock` queue. Each can run while the gateway builds.
Keep the dedicated test directory physical. A symlink could point to a
target protected by a different lock, so the runner rejects it.
Use the exact library command above with up to one test filter. Extra flags
or a custom `CARGO_BUILD_BUILD_DIR` keep the normal gateway queue. Check
prompt data with `bun packages/gateway-rust/tooling/extract-prompt-assets.mjs --check`
and verify selection against the reference with
`node tests/contract/run.mjs test --test gateway_rust_prompts`. Test pairing
through the gateway using the `binary_node_credentials` integration suite.

For provider usage tests, run
`node packages/gateway-rust/run.mjs test -p jait-gateway-providers --lib services::`.
The first run fills a separate build cache. This focused library command
with or without the test filter can run while a gateway build holds its lock.
Additional Cargo flags or a custom `CARGO_BUILD_BUILD_DIR` use the shared
gateway queue. The gateway re-exports the existing service names.
A plain `test --lib` still runs unit tests from all gateway workspace members.

The desktop and messenger packagers, web and shell asset utilities, Matrix
setup, ACP helpers, and evaluation replay also build without the gateway
application. Their workspace binary names still work. For example:

```bash
node packages/gateway-rust/run.mjs build --bin jait-package-desktop
node packages/gateway-rust/run.mjs build --bin jait-acp-binary-launcher
```

The native preflight lists denominator, component-record count, missing or
duplicate mappings, unsupported statuses, missing-input, and reference-drift
issues before the frozen runner copies the checkout or builds dependencies.
Every inventoried source needs a ledger record, including unported sources;
the reference inventory must also match source names on disk, including gateway
entrypoints outside `src`. Correcting either denominator alone cannot conceal
missing records. The read-only progress audit uses the same mapping checks and
reports ledger, reference-inventory and filesystem counts separately. Its reference declaration totals
include retained tests, whose fingerprints follow their archived sources and
whose original paths must remain absent. None of these checks grants new credit.
An `unreviewed` native record tracks a newly inventoried source without claiming
either absence or implementation. Changed verified references lose their credit
pending a new review; retain their historical reviewed hashes and evidence rather
than replacing those hashes merely to pass preflight.
The API inventory check covers route and binary-test mappings separately. Review
the affected mappings before regenerating the API inventory with `--write`.
The frozen runner tests the ledger's differential targets by default. Pass
`--full-contracts` when the entire contract suite is needed.

On Linux, build and test commands through the two Node runners use `flock` to
queue against the main checkout, including linked worktrees and frozen copies.
Admission times out with exit 75 after 15 minutes. On hosts with
`/usr/bin/python3`, a handoff to another job during that interval allows one
additional interval (30 minutes total). Explicit `JAIT_RUST_QUEUE_WAIT_SECONDS`
limits stay fixed. The compiler queue is separate and keeps its own deadline.
An admitted command has a 60-minute deadline. The terminal prints the admission
time and the deadline.

Use `node packages/gateway-rust/run.mjs queue` on Linux with Python 3 to
inspect command and compiler locks. Add `--json` for scripts. Registered
commands show wait and run times in seconds. Older processes and the
separate compiler guard expose only process age. When both groups are
waiting, a deployment gets priority after an ordinary command and the
oldest ordinary command goes next after a deployment.

In a Linux Git checkout the gateway runner shares overlapping `build`,
`test`, `check` and `clippy` requests with matching arguments, environment,
and file identities and change times for tracked and non-ignored untracked
files. Followers receive the leader's output and exit status on completion.
Later requests run again. Set `JAIT_RUST_SHARE=0` for independent executions,
including tests that depend on changing external state or ignored inputs.
Nested commands and trees without Git metadata run independently.

On those Python-equipped Linux hosts, a top-level `translated-report` copies
`tail_static` before releasing the lock for discovery and execution. Native
gateway library tests selected with `test -p jait-gateway --lib` also run
private copies by default, including simple filters and common test flags
such as `--exact` after `--`. Set
`JAIT_RUST_ISOLATE_FILTERS=0` for tests that need Cargo's runtime environment
or exclusive fixtures. Nested commands preserve their caller's lock.

Overlapping matrix requests for the same checkout, suite list, input hashes
and build environment can share the latest completed build. Each request
checks its own inputs and executable copies. Later requests still invoke Cargo.
The queue stays held during tests that can launch binaries from a shared Cargo target. Native `check` and both
runners' `clippy` commands can proceed during that test-execution wait: they emit
metadata, not replacement test/gateway executables. Their heavyweight compiler
processes still use the same one-at-a-time compiler queue. This also applies
when the artifact retention helper sets the exact same executable compiler
guard. With an unavailable guard, a custom wrapper, a conflicting Cargo wrapper
setting, or `JAIT_RUSTC_QUEUE=off`, they retain full
command admission instead. Cargo's own target-directory lock still applies, so
a check using the exact same target as an active Cargo test may still wait.
The `coverage` and `interfaces` commands in `tests/contract/run.mjs` share a
separate audit lock and Cargo target. They can run while the gateway builds.
The native source review uses one gateway admission for the build and every
test executable in its batch. Formatting and native preflight need no lock.

For migration loops, use a terminal deadline of at most 60 minutes per
verification command. Wait on that command's own execution ID. When a queue
deadline expires, inspect the holder before retrying and keep the timeout as a
blocked result in the run log. Waiting for all Cargo processes to exit can keep
a loop idle as successive jobs take the slot.

Use the same runner, Cargo profile, incremental setting and target directory
throughout a loop to keep its cache warm. A focused `test --lib <filter>` avoids
building the integration binaries; name the affected `--test` targets when
binary/HTTP coverage is needed. These focused commands are not substitutes for
the frozen batch gate. Do not start a duplicate build just because another
terminal is waiting; inspect its run evidence first.
Keep native, contract and frozen-source cache isolation intact. In particular,
do not force their intermediate `CARGO_BUILD_BUILD_DIR` paths together: some
contract tests launch nested native Cargo builds, which can wait on their
parent's shared cache lock, and test executables embed source-root paths.

In a controlled local comparison with a warm native `check --lib` and a
five-second job occupying test/binary admission, elapsed check time fell from
5.43 s to 1.02 s after compiler-only admission. This measures removed queue wait,
not faster Rust compilation or full-suite throughput; the cold baseline check
still took 3m51s. Compiler and publication serialization are retained.

The full contract command (`node tests/contract/run.mjs test`) learns suite
durations from successful runs and starts slow ordinary suites earlier on later
runs. Translated/source-review priorities and worker/thread bounds are unchanged.
Every executable still comes from fresh Cargo discovery; timing hints never
skip tests, compilation or documentation checks. Focused `--test` commands are
still serial unless parallel execution is explicitly requested.

For independent focused contract suites, opt in to the same bounded worker pool:

```bash
node tests/contract/run.mjs test --parallel \
  --test gateway_rust_node_state --test gateway_rust_messenger_presence
```

This compiles only the selected Cargo test targets once, then runs their
executables with the existing worker/thread bounds, cancellation and build-queue
ownership. `JAIT_CONTRACT_WORKERS` controls suite workers as it does for the
full run. Only repeated `--test <target>` selectors are accepted in this mode;
an optional `-- <filter> [--exact]` applies one test-name filter to each selected
executable. Use ordinary commands for other Cargo/test flags and isolated
`source_review` checks. Select only suites that can run independently. A selected run
records its targets in the report, does not add unrelated unit/doc tests, and
preserves timing hints for unselected suites. It is not complete gate evidence.

For example, focus on session-related regression cases across two suites:

```bash
node tests/contract/run.mjs test --parallel \
  --test gateway_rust_application --test gateway_rust_sessions -- session
```

Matching follows the Rust harness: substring by default, or full test-name
equality with `--exact`. Filtered runs announce and record their test arguments
and never replace full-suite timing hints. A filter may match no cases in a
target, just as with Cargo; check the per-suite logs, not only the process exit.
Worker/thread overrides are not accepted after `--`. A warm real-Cargo fixture
running the same exact case in two targets took 554 ms serially and 307 ms with
two workers; this is not a full-suite or compiler speed claim.

A warm real-Cargo fixture with two selected 450 ms integration suites took
945 ms serially and 507 ms with two workers. Deliberately failing unselected
unit, integration and documentation tests verified the selection boundary.
This is a focused-fixture result, not a full-suite or compiler speed claim.

Hints live in `.jait/artifacts/contract-parallel/suite-timings.json`, scoped to
the manifest and target directory. The first run uses discovery order. Missing
hints do not block tests; invalid or incompatible hints warn and use discovery
order. Failed/cancelled runs and failed documentation checks do not replace the
last successful timings. Removing this one file resets the learned ordering.

A controlled warm Cargo fixture with three real test binaries and two workers
completed in 1.95 s in discovery order and 1.50 s with learned ordering; a second
run measured 1.93 s and 1.48 s. The fixture fixes artifact-message order to
reproduce a long tail, with identical compilation and tests in both cases.
These results measure scheduling overhead and tail reduction, not raw compiler
speed or a measured improvement for the entire Jait contract suite.

Both Cargo runners share the small-cgroup incremental-compilation guard. The
effective budget is the tightest `memory.high` or `memory.max` in the current
scope or its mounted ancestors, even when the leaf reports `max`. Below 16 GiB,
gateway-dependent builds generally default to `CARGO_INCREMENTAL=0` to avoid
query-graph memory throttling. The local dev build above is the exception.
The exception also accepts `--timings`, offline and verbosity flags. CI, release
and workspace builds, tests, and requests for more than two jobs retain the
general policy. Native automatic job budgeting uses that
same inherited limit; contract builds default to two compiler jobs. The isolated
source-review crate keeps its own incremental-compilation default.

An explicit `CARGO_INCREMENTAL=1` or `0` still wins, and unlimited/large scopes
retain Cargo's default. Changing the setting can require one cold rebuild;
keep it stable across a loop afterward. This is a memory-throttling safeguard,
not a claim that non-incremental builds are always faster. Runner environments
and tooling regressions are checked in a temporary 6 GiB high / 8 GiB max scope;
no intentionally throttled full build is used as a speed benchmark.

Compiler jobs and suite workers are separate controls. Direct and parallel
contract commands honor `CARGO_BUILD_JOBS`, then `JAIT_BUILD_JOBS`, with two jobs
when neither is set. Use one job to reduce overlapping compiler/linker memory;
request more only after measuring available headroom. This does not raise
cgroup limits, bypass the heavyweight compile queue, or change
`JAIT_CONTRACT_WORKERS`. Invalid job values are passed to Cargo, which reports
an error instead of silently substituting two. Run metadata and parallel reports
record the requested compiler-job budget.

In a controlled cold Cargo fixture with four independent 450 ms dependency
build scripts, one/two/four jobs completed in 3.34/1.81/1.11 s respectively.
Observed maximum overlapping dependency builds were exactly one/two/four.
This verifies the override and potential dependency-build parallelism; it is
not a measured gateway compile-time or production-memory improvement.

A `jait_gateway` compile peaks near 7 GB, so two at once exhaust the host's
memory and both stall for hours. `packages/gateway-rust/tooling/rustc-queue.sh`
admits one at a time per main checkout, whatever worktree, frozen copy or target
directory it builds. Other crates pass straight through. The Node runners and
`scripts/artifact-retention.py` pass it to Cargo as `RUSTC_WRAPPER`. A waiting
compile prints the current holder and gives up after 15 minutes. A compile
gets 30 minutes once admitted, after which GNU `timeout` kills its process group.
Admissions and wait times are logged to
`.jait/artifacts/gateway-rust/rustc-heavy.lock.log`. For shorter deadlines, set
`JAIT_RUST_QUEUE_WAIT_SECONDS` for either queue, `JAIT_RUSTC_TIMEOUT_SECONDS` for
the compiler, or `JAIT_RUST_COMMAND_TIMEOUT_SECONDS` for the Node runners.
To queue bare `cargo`
commands too, run `packages/gateway-rust/tooling/install-rustc-queue.sh` once
per host user. It sets `build.rustc-wrapper` in `~/.cargo/config.toml`; delete
that line to undo. `JAIT_RUSTC_QUEUE=off` skips the queue for one command. Use `node packages/gateway-rust/run.mjs snapshot`
to get a private gateway executable for a standalone preview or smoke test. The
command prints its path and saves the binary and input hashes beside it. Pass
that path as `JAIT_RUST_BINARY` to the Chromium smoke runner at
`tests/e2e/scripts/run-rust-gateway-smoke.mjs`. If you pass Playwright options,
include the spec names so Playwright runs the intended suites. The shell smoke
launcher at `packages/gateway-rust/tooling/smoke/start.sh` uses `SMOKE_GATEWAY_BIN`.

Native build and test logs are under `.jait/artifacts/gateway-rust/cargo-runs/`.
Focused and full contract runs log to `contract-runs/` in the same directory.
The native gate saves `run.json`, source hashes, stage timings, and its report
under `.jait/artifacts/gateway-rust/native-progress/runs/`. Read `run.json` and
`validation.log` after a terminal disconnect before starting a replacement run.
A completed gate also publishes `native-progress/report.json` for existing consumers.

The internal TypeScript differential driver shares Bun's source-validated
transpiler cache at `.jait/artifacts/contract-bun-cache` within each source root.
It caches compiled code only: every call still starts a fresh Bun process with
its own HOME, temporary directory and application state. Frozen source roots keep
separate caches. Cache paths must be physical directories; on Unix the cache is
private (`0700`). Preparation errors are reported rather than silently bypassed.
Remove a cache only while its reference processes are stopped.

The focused `internal_driver_transport` gate checks concurrent callers, runtime
isolation, cache permissions, symlink rejection and source edits with restored
timestamps. A live connected-node reference probe with nine alternating
measurements returned identical JSON and measured 661 ms median with fresh
per-call caches versus 545 ms with shared transpilation. Each uncached call
recreated 36 cache files; this is reference-startup evidence, not a Rust compiler
or full-suite speed measurement. Other reference transports are unchanged.

Failed contract suites print the same final 8,000 UTF-16 units while reading at
most 32,000 bytes of the log, rather than loading an arbitrarily large file.
Complete logs remain available at the reported paths. This bounds failure-report
I/O and allocation without shortening test waits or changing failure status.

POSIX process-group cleanup checks for exit during its existing 300 ms TERM
grace, returning promptly once the group is gone instead of always sleeping.
Resistant groups still receive the full grace before KILL and retain the
one-second post-KILL deadline, using a monotonic clock. A controlled cooperative
descendant fixture completed cleanup 19-21 ms after its TERM handler, versus
300-302 ms before; this is not a compiler or full-suite speed measurement.
