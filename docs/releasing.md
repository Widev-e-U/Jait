# Public releases

Use [scripts/release.mjs](../scripts/release.mjs) for every version bump, from the repository root. The gateway package version in [packages/gateway/package.json](../packages/gateway/package.json) is the source of truth. Let the script own version edits, the changelog, and the release commit.

```bash
node scripts/release.mjs --bump patch --dry-run
node scripts/release.mjs --bump patch
node scripts/release.mjs --bump minor --also shared,web
node scripts/release.mjs --set 0.1.960 --notes "Prose paragraph for the changelog."
```

The script defaults to `origin` and `main`. It validates the branch and checks for an existing tag. Commit or stash edits to `packages/gateway/src`, `packages/shared/src`, `packages/gateway/bin`, and `packages/gateway/scripts` first. The interface manifest fingerprints those paths, and its clean-source check still applies with `--allow-dirty`.

The script runs the required unit, workflow/deployment, and browser-tool checks before editing versions. For releases that include Rust gateway changes, also run the full [Rust migration and contract checks](gateway-rust-migration.md). An ordinary TypeScript release uses the script's standard test gates.

1. The script bumps the gateway version and the changed subpackages selected with `--also`. It generates the newest-first changelog entry from non-merge commits since the prior release tag, including subjects and short hashes.
2. It refreshes [the interface manifest](../tests/contract/interfaces.json), runs `release:check`, and commits just the release files as `chore(release): v<version>` by default. A failure before the commit restores the release edits.
3. It pushes with a normal Git push. If the push fails after the commit, the release commit remains local. Use `--no-push` to create the release commit locally as an explicit choice.
4. [The release workflow](../.github/workflows/release.yml) detects the version change on `main` and creates the `v<version>` tag. It publishes the npm packages in dependency order, skips already-published versions, builds the Windows desktop and Android artifacts, and attaches the artifacts to the GitHub Release. The separate [CI workflow](../.github/workflows/ci.yml) runs lint, typecheck, and tests for pushes and pull requests targeting `main`. Use the workflow for tagging and npm publication. The workflow also accepts a `v*` tag push or `workflow_dispatch` as triggers.

`node scripts/release.mjs --help` lists the full options, including `--message`, `--date`, `--remote`, `--branch`, `--allow-dirty`, and `--self-test`. `--skip-checks` skips the version-source check. The required release tests still run. A dry run previews without writes, commits, pushes, or tests.

For a server upgrade after publication, install `@jait/gateway@<version>` with `npm install -g` and restart the service. For deploying a checkout to the local Linux/systemd gateway, follow the [verified local deployment guide](local-deployment.md).
