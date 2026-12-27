## Executable selection

Use Cargo's `--bin jait-gateway` selection for the repository's gateway build command. Keep the general Node runner available for full workspace builds, explicit package selection, and tests. The CI lane uses the general runner to compile every workspace target it previously built.

## Workspace boundaries

Move the ACP launcher and registry, Codex event mapping, usage accounting, retry policy, MCP descriptors, and provider process lifecycle modules into `jait-gateway-providers`. The new crate depends on `jait-gateway-core`. Keep the app-specific provider adapters in the gateway and preserve its existing module paths with re-exports. Keep the provider unit test names available to the full native suite, and allow focused checks and tests to select the provider package directly.

Fingerprint the workspace crate sources when publishing a gateway binary snapshot.

## Verification

Record the current and focused build timings with the same toolchain and target cache. Use Cargo's timing report to distinguish actual compiler work from lock waits. Check the extracted package and exercise the gateway executable.

The pre-change Rust 1.98 dev build took 363.92 seconds on the 12 GiB terminal.
Build admission took 173.33 seconds. Cargo spent 190.4 seconds in the build,
including 160.62 seconds in the gateway library and 10.32 seconds in the gateway
executable. The utility builds largely overlapped the gateway executable.

Cargo's unit graph selects one binary for the local build and 13 for the full
workspace. With warm dependencies, touching a provider source file and running
the package check took 1.78 seconds without compiling the gateway application.

All 103 provider tests passed using the separate target cache after the shared
queue timed out. The first run took 57.13 seconds with dependency compilation.
The warm repeat took 0.70 seconds.

The focused gateway rebuild succeeded and the executable reported version
`0.2.18`. Build admission took 820.69 seconds. Cargo took 245.26 seconds,
including 224.93 seconds for the gateway library and 14.33 seconds for the
executable. The tests and rebuild ran on a shared host with other Rust work, and
the checkout changed between the two gateway measurements. This comparison
establishes the smaller target set and leaves a full-rebuild speedup unverified.


## Build and packaging tools

Create a workspace package for the binaries that stage assets, package desktop
and messenger runtimes, embed shell integrations, or set up Matrix. Move their
implementation modules with them. Keep their binary names and CLI contracts so
existing workspace commands still resolve. Update the contract suites and
native source mappings to follow the moved modules.
Move the ACP launcher and supervisor to the providers package and the replay
CLI to the evaluation package. The existing workspace binary selectors resolve
these targets directly.

Compare the Cargo unit graph before and after the split for the gateway and
desktop packaging commands. Build and test the new package and check the
gateway executable through its usual workspace command.


A Rust 1.103 nightly Cargo unit graph comparison using the existing `--bin`
selectors shows:

| Binary | Units before | Units after |
| --- | ---: | ---: |
| `jait-package-desktop` | 583 | 99 |
| `jait-acp-binary-launcher` | 583 | 221 |
| `jait-acp-supervisor` | 583 | 221 |
| `jait-eval-replay` | 583 | 56 |
| `jait-gateway` | 583 | 583 |

The standalone tools graphs contain no gateway application units. The gateway
graph excludes the new tools package and its library has 5,700 fewer lines to
compile. Workspace build selection still includes all nine moved binaries.

With Rust 1.98 and a separate warm target cache, the desktop packager built in
1.79 seconds and repeated in 0.46 seconds. The ACP launcher built in 10.24
seconds and repeated in 0.43 seconds. Evaluation replay took 7.30 seconds with
some dependency compilation and 0.42 seconds warm, matching all four reference
outcomes. These times record the new workflow. The comparison above measures
selected units on both sides.

All 78 build-tools package tests and six ACP supervisor tests passed. The two
Matrix tests that also failed before the move now use the fixture's configured
host port and the existing initialized runtime. The HTTPS fixture needs an
empty OpenSSL configuration on this host because the system configuration
creates a CA certificate. The pre-split test fails the same way. The isolated
packaging and shell-copy contract suites passed 16 tests, and both shell asset
wrappers were exercised. Native preflight still reports existing TypeScript
reference inventory drift.

### Gateway boot verification

The first gateway build after the tools split succeeded on Rust 1.98 using a
separate warm dependency cache. It took 310.61 seconds wall time, including
108 seconds for the library compiler slot and 8 seconds for the executable
slot. After admission, the library took about 182 seconds and the executable
about 12 seconds. The resulting binary reported version `0.2.18` and returned
HTTP 200 on `/health` with isolated state. The source and cache differences
between this run and the baseline limit what the timings establish about
gateway rebuild speed.

Two gateway source files changed during the first build. The follow-up rebuild
took 279.35 seconds wall time, including 96 seconds waiting for the executable
slot, and also returned HTTP 200 on `/health`. An immediate no-change build
using the same isolated cache took 1.04 seconds.

## Local gateway rebuilds

The runner currently disables incremental compilation whenever the inherited
cgroup limit falls below 16 GiB. This makes even a one-function edit recompile
the entire gateway in the usual 12 GiB terminal. Measure a focused dev build
with two jobs and a persistent incremental cache on that host. Use the existing
runner, target directory, compiler lock and command queue. Keep smaller scopes,
tests, release builds, contract runs and workspace builds on their existing
policies. Respect explicit Cargo settings and avoid switching toolchains.

Compare the first build with a repeat after a small implementation change and
a no-change run. Check for memory throttling, record queue waits separately,
and verify the resulting executable with isolated state.

### Measurements on the 12 GiB terminal

The focused local dev command enables incremental compilation with up to two
jobs at limits from 12 GiB to below 16 GiB. Additional targets, profile or
job flags, CI and explicit incremental settings keep the existing policy.
Nine CLI fixture cases verified the environment passed to Cargo. The 22
runner and compiler queue tests passed.

With warm external dependencies, the first Rust 1.98 incremental build took
247.46 s after admission plus 262.12 s waiting for the queue. Peak terminal
memory was 8.68 GiB with no memory.high or OOM events. A separate nightly
build took 170.82 s with a different starting cache. Both used two jobs.
The initial cost matters for one-off builds.

Using the new defaults on Rust 1.98, rebuilding after edits to the gateway
library took 83.50 s after admission plus 380.58 s waiting. This included
an edit to small_utils.rs and a concurrent runtime/utcp.rs change before
admission. The earlier non-incremental Rust 1.98 measurement took about
183 s after admission in a different target directory and source state.
These runs measure local workflows, not a controlled speedup ratio.

Restoring only the body of small_utils::is_record took 55.26 s in Cargo
(55.52 s including runner overhead after admission). The queue added
205.34 s, for 260.86 s total. Source hashes were stable throughout that run.
The terminal recorded no memory throttling or OOM events. The resulting
gateway returned HTTP 200 and healthy=true on /health with isolated state.
The additional no-change timing was cancelled while waiting behind a
release build, so the earlier 1.04 s result applies only to the old setup.
