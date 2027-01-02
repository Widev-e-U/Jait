# Generated output retention

## Artifact paths and screenshots

- Save screenshots under `.jait/shots/` and reports, logs, exports, recordings, and other generated artifacts under `.jait/artifacts/`. Create the directories when needed.
- Give browser and preview screenshot helpers an explicit project-local output path. Use project-local paths for other tools too. If a tool can only emit to a system temp path, copy the result into `.jait/` and report that project path.
- Anchor paths on `__dirname` or `import.meta.dirname` to keep them independent of the working directory. E2E specs must use `path.resolve(__dirname, '../../.jait/shots')` for screenshots.
- Run `bun run check:artifacts` after changing spec output paths. The check is also part of `bun run healthcheck` and rejects system-temp output, CWD-anchored paths, and screenshots outside `.jait/shots/`.

## Disposable build output and test sandboxes

Normal editing access is unchanged. Throwaway builds and test copies go in
`.jait/artifacts/disposable/<task>-<unique-id>/`; source, review work and useful
reports stay outside it. Existing source locations and report consumers continue
to work. Nothing is relocated automatically.

Use the Linux helper from the repository root:

```bash
python3 scripts/artifact-retention.py --run check -- cargo check --manifest-path packages/gateway-rust/Cargo.toml
python3 scripts/artifact-retention.py --run fixtures -- bash -c 'mkdir "$JAIT_DISPOSABLE_DIR/fixtures"; your-test-command'
bash scripts/jait-artifact-retention.sh --dry-run
```

The helper creates unique output, exports `JAIT_DISPOSABLE_DIR`, `CARGO_TARGET_DIR`
and `TMPDIR`/`TEMP`/`TMP`, and holds a shared lock on its output directory that
children inherit. On Linux it also sets `RUSTC_WRAPPER` to the
[gateway compile queue](map/release-deployment-rust.md#local-rust-verification)
unless a wrapper is already set. The fresh target rebuilds every dependency, so
repeated `packages/gateway-rust` builds belong in `node packages/gateway-rust/run.mjs`,
which keeps its target warm. The daily cleaner skips locked output and reclaims other
expired directories. Runs already started with the old repository-wide lock
continue to defer cleanup until they exit. Existing dedicated test entrypoints
can keep their isolation conventions. Put copied fixtures inside
`$JAIT_DISPOSABLE_DIR`. Keep evidence, patches, exports, and authored reviews in
their established project locations outside `disposable`. Copy useful results
out before finishing. Pin unfinished work with `.keep` and remove it when done.
Keep valuable source changes in their normal source locations.

The offline test runner releases its own private executable copies after all
cases pass, integrity checks finish and the verified report is saved. The
runner checks file identities again before removal. Failed runs, pins, nested
checkouts and changed files defer removal. The original compiler output and
the input list, test logs and report in `.jait/artifacts/gateway-rust/matrix-batch-*`
remain available.

The daily cleaner defaults to seven days since the last content change. In a
disposable task, an empty top-level `.retention.lock` and its parent directory
timestamp do not count as output. The cleaner must hold both the task directory
lock and that file lock before removing old content. It checks every child
timestamp and keeps a candidate if a directory lacks write or search access.

`.keep` or any nested Git checkout protects a candidate. Live same-user processes
using the candidate through cwd, executable, open files, absolute arguments or
environment also protect it. The systemd user manager (verified by MainPID), its
login and GPG helpers, and exited zombies are excluded from activity checks.
The restricted Zword worker is recognized only under the installed server in the
gateway service with its standard store and samples paths. The server itself
is still inspected. Other inaccessible live processes or incomplete/oversized
scans stop the sweep safely. These process checks supplement the lock for
legacy jobs. Launch new scratch jobs through the helper to avoid start/delete
races. A remote consumer without a local process must pin output with `.keep`.

Legacy discovery covers only:

- Compiler profiles `debug`/`release` with Cargo metadata, `.cargo-lock`, `deps`
  and `.fingerprint`, underneath a directory with valid `.rustc_info.json`.
  Only those profiles are removed, preserving surrounding source and reports.
- Known fixture producers: `rust-test-tmp/jait-*`,
  `source-review-build-tests/roots-*`, and `parallel-contract-tests/run-*`.

- `contracts/<run UUID>/driver-<UUID>` and `source-review/<run UUID>/driver-<UUID>`
  only when their top level consists of `input.json`, `output.json`, `stderr.log`,
  `home/` and `tmp/`. The parent report, logs and mutation copies stay in place.
  Pin a run with `.keep` to retain the raw driver inputs and outputs too.

Other UUID run directories, review folders, contract reports, model downloads,
source snapshots and trash outside the artifact root are preserved. Names alone
never authorize deleting contract/review work. No symlink is traversed, mount
boundaries stop scanning, and each scan has a one-million-entry limit. Legacy
Cargo discovery inspects two levels of artifact directories (six under
`source-review-authoring`) and skips source/dependency trees and UUID run
interiors. Deeper or differently located legacy caches require explicit review;
new disposable output has no discovery naming dependency.

The tracked wrapper is intended for the existing daily user timer. On this host,
`~/.local/bin/jait-artifact-retention.sh` delegates to this repository's wrapper;
the timer remains at 04:20 UTC with up to 20 minutes jitter. `JAIT_ARTIFACTS` and
`MIN_AGE_DAYS` override the root and age. The old blanket `contracts` exclusion
and name-only UUID deletion policy are replaced. No gateway restart is required
for retention. Updated provider guidance takes effect on newly constructed
prompts; `AGENTS.md` documents the convention immediately.

## Project disk janitor

On Linux, `bun run disk:janitor` previews project cleanup alongside gateway
cleanup when run as a regular user. `bun run disk:janitor:apply` applies both.
Root invocations skip project artifacts. The daily user timer runs the same
Python retention helper independently of the gateway. Use `python3
scripts/artifact-retention.py --dry-run` to preview only the project portion.

The source-review build and parallel contract test suites remove the scratch
roots they created when their suite finishes. The daily job handles leftovers
from interrupted runs. It also checks `<workspace>/.jait/artifacts/disposable`
under direct workspace children of the artifact root, using each workspace's
own retention lock. It does not search nested workspaces for legacy caches.

Local deployment cleanup follows the [runtime history policy](local-deployment.md#runtime-history).

## Size accounting

- `scripts/artifact-retention.py` collects sizes during the same abort-on-partial eligibility walk used for cleanup. Dry-run and applied output report logical apparent bytes and allocated per-file `st_blocks*512`, deduplicated by `(st_dev, st_ino)` within each candidate. Totals sum per-candidate values, so a hardlink shared between candidates counts once per tree and actual reclaim can be lower. Directory blocks are excluded. A zero inode sentinel disables dedup for that entry rather than collapsing unrelated files.
- The TypeScript and Rust disk janitors retain `bytes` / `bytesReclaimed` as the legacy per-entry apparent-size sum, including repeated hardlink entries. New `logicalBytes` / `logical_bytes` fields report deduplicated apparent size, and `allocatedBytes` / `allocated_bytes` report deduplicated per-file allocated blocks. The Rust measurement stays inside its existing bounded, handle-relative traversal and budget checks.
- Allocated totals are estimates of the selected trees' file blocks, not guaranteed reclaim. Hardlinks outside the selected trees or across separately measured janitor entries, reflinks, compression, and unavailable block data can make actual reclaim different. Size measurements never authorize deletion; all existing ownership, activity, symlink, mount, lock, and retention protections remain authoritative.

Behavior checks: `python3 scripts/artifact-retention.test.py`.
