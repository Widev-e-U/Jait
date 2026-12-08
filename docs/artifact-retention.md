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

The default is seven days since **all** contents were last modified. `.keep` or
any nested Git checkout protects a candidate. Live same-user processes using the
candidate through cwd, executable, open files, absolute arguments or environment
also protect it. Known systemd login and GPG helpers and exited zombies are excluded from activity
checks. Other inaccessible live processes or incomplete/oversized scans stop
the sweep safely. These process checks supplement the lock for legacy jobs;
launch new scratch jobs through the helper to avoid start/delete races. A remote
consumer without a local process must pin output with `.keep`.

Legacy discovery covers only:

- Compiler profiles `debug`/`release` with Cargo metadata, `.cargo-lock`, `deps`
  and `.fingerprint`, underneath a directory with valid `.rustc_info.json`.
  Only those profiles are removed, preserving surrounding source and reports.
- Known fixture producers: `rust-test-tmp/jait-*`,
  `source-review-build-tests/roots-*`, and `parallel-contract-tests/run-*`.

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

Behavior checks: `python3 scripts/artifact-retention.test.py`.
