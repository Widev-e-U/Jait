---
name: dependency-review
description: "Review external dependencies for security fixes, upgrades, retirement, and replacements."
---

# Dependency Review

Deliver a dated, prioritized review grounded in the versions the project actually resolves and the features it uses. A review leaves manifests and lockfiles untouched unless the user also asks for upgrades.

## Collect evidence

Run from the project root. Set `SKILL_DIR` to the base directory returned by `skills.read`. In Jait, use the integrated terminal and give the process time to finish. crates.io requests are paced, so a large review can take several minutes.

```sh
node "$SKILL_DIR/scripts/dep-scan.mjs" \
  --out ".jait/artifacts/dependency-review/$(date -u +%F)"
```

The scanner writes `dep-scan.md` and `dep-scan.json`. It collects direct manifest entries, registry version and maintenance signals, and advisory matches for resolved npm and Cargo versions and simple Python pins. It sends dependency names and versions to public registries and OSV. Check that the selected manifests and locks contain only dependency identifiers that may be shared. Use `--exclude` only when it removes the relevant manifests and lockfiles from the query. Use `--skip-signals --skip-osv` for a local inventory if any remaining identifiers are private or network access is unavailable.

Check parser gaps, registry errors, and skipped stages. Version labels are approximate semver comparisons. Confirm range compatibility with the native resolver, especially for exact pins, Cargo target features, npm aliases and peer dependencies. For Jait, check Gradle and the Android wrapper, Docker base images and installed OS packages, vendored browser assets, and unpinned Python separately when relevant. Compare the current lockfiles to the last review to see which findings remain.

## Triage and compare

- Trace each priority match to the owner using `bun why <package>` or `cargo tree --locked -i <crate>@<version>` in the owning workspace. Use target and feature flags for platform-specific Rust builds. Inspect the lockfile when the installed tree omits a workspace or nested version.
- Check the upstream advisory, release notes, and registry before recommending a target. Confirm the fix is published and selectable with the toolchain. Deduplicate aliases, and check remaining copies after a candidate update.
- Read actual call sites. Identify production, optional, build, and test exposure and the user input reaching the relevant code. Separate confirmed applicability from one inferred from the lockfile. Prefer an in-range patched resolution or parent upgrade where it fixes the graph. Use a major upgrade only with its compatibility and migration work identified.
- For abandonment, excess complexity, or missing fixes, compare keeping/upgrading, removing, and plausible replacements. Check the APIs used, maintenance, licensing, runtime/platform support, transitive dependencies, data and wire compatibility, and the tests needed to retain behavior. Recommend retaining the existing library when the proposed swap offers no concrete benefit.

## Record the decision

Write a short report with the checked scope and gaps, prioritized actions, current and proposed versions, dependency paths, evidence links, and the smallest verification for each step. Include the reasons for any meaningful deferrals. Keep raw scan output alongside the report and distinguish confirmed facts from upgrade candidates that still require a test run.
