# Jait repository guidance

Jait is a local-first, general-purpose agent harness. It connects the user's chosen model to tools with visible, consent-controlled execution.

## Find the owning code or guide

| Working on | Start here |
| --- | --- |
| Chat, sessions, threads, tools, consent, or terminal execution | [System Map](docs/map/AGENTS.md) |
| Setup, builds, tests, coding conventions, or PRs | [Contributing](CONTRIBUTING.md) |
| Web UI, visual design, or accessibility | [Jait UI standard](docs/ui-standard.md) |
| Product direction | [Vision](docs/vision.md) and [security roadmap](docs/security-roadmap.md) |
| Security assessment | [Security assessment guidelines](docs/security-roadmap.md#security-assessment-guidelines) |
| Rust gateway | [Migration gates](docs/gateway-rust-migration.md), [session ownership](docs/gateway-rust-architecture.md#session-ownership-and-concurrency), and [coverage claim gate](docs/gateway-rust-replacement-board.md#coverage-claim-gate) |
| Rust concurrency or capacity | [Capacity measurements and gates](docs/gateway-rust-capacity.md) |
| Memory scope, privacy, and provenance | [Memory model](docs/memory-model.md) |
| Screenshots, artifacts, and scratch builds | [Artifact paths and retention](docs/artifact-retention.md) |
| Chat trace lookup, live previews, or container builds | [Chat lookup](CONTRIBUTING.md#looking-up-a-jait-chat), [previews](CONTRIBUTING.md#live-previews), or [container ownership](CONTRIBUTING.md#containers-and-worktree-copies) |
| Other docs | [Documentation index](docs/README.md) |

## Source layout

- `packages/gateway-rust` is the only actively developed gateway. Make all gateway changes and add regression tests there. The TypeScript gateway in `packages/gateway` is retired from active development.
- Never run TypeScript gateway tests, directly or through a broader test command. Use the Rust gateway checks below for all gateway verification.
- Put domain logic under `packages/*/src`, shared schemas and types in `packages/shared`, typed client calls in `packages/api-client`, and UI concerns in `apps/web/src`.
- Put Playwright specs in `tests/e2e`. Shared test shims live in `tests/shims`.

## Rules that apply across the repository

- Use OpenSpec for development. Write or update the proposal, design, requirements with scenarios, and tasks before implementation. Validate with `openspec validate <change> --strict` and verify behavior against the scenarios.

- Preserve consent, path boundaries, and SSRF protections for tool and surface changes. Follow the assessment guidelines for authorized private-network checks.
- Before claiming Rust coverage, check the ledger against live source and run the coverage gate. Preserve client-facing contracts and follow the migration gates for production cutover.
- Save screenshots in `.jait/shots/` and other generated artifacts in `.jait/artifacts/`. Use the artifact retention helper for disposable builds and fixture copies.
- Build and test `packages/gateway-rust` with `node packages/gateway-rust/run.mjs`, whose target stays warm, rather than a fresh retention target. Each `jait_gateway` compile needs about 7 GB and waits for any other one. See [local Rust verification](docs/map/release-deployment-rust.md#local-rust-verification).
- For repeated local Rust gateway checks, default to nightly incremental. Use `RUSTUP_TOOLCHAIN=nightly CARGO_INCREMENTAL=1 CARGO_BUILD_JOBS=2 node packages/gateway-rust/run.mjs check --tests` for the full check. Keep the same settings for focused checks and reuse the same checkout and compiler version throughout the loop.
- This overrides the runner’s low-memory safeguard on the measured 12 GiB host. Use runner defaults if memory is tighter, builds throttle, or nightly is unavailable. Keep heavy gateway compiles serialized and use the prescribed toolchain for CI and release verification. `check --tests` does not run tests.
- For changes to prompts or the node command, use `node packages/gateway-rust/run.mjs test -p jait-gateway-prompts --lib` or `node packages/gateway-rust/run.mjs test -p jait-gateway-node-command --lib`. These can run while the gateway builds. Keep the integration checks for changes that affect callers.
- Batch related Rust edits before compiling. Use `bun run test:gateway:batch` with repeated `--lib FILTER` and optional `--recovery --steering` for focused checks. A `--lib` filter still builds the entire gateway unit-test executable. In a 12 GiB terminal, leave `CARGO_INCREMENTAL` unset for that batch to use the runner’s memory guard. For repeated offline matrix checks use `bun run test:gateway:matrix --refresh --group floorplan` with any additional `--case SUITE TEST` selections. Keep one stable name per independent stream with `--refresh NAME` or `JAIT_RUST_VALIDATION_RUN`. A new name recompiles dependencies. Use `--frozen NAME` to test an existing snapshot without refreshing it. Check `bun run test:gateway:reviews` before closing out review changes. Keep the full gates and serial native review. See [focused Rust batches](docs/map/release-deployment-rust.md#focused-rust-batches).
- Give each migration verification command its own terminal deadline of at most 60 minutes. Wait on that command's tracked execution. If admission times out, inspect the holder and record the blocker before retrying. Avoid a separate watcher that waits for the entire Rust queue to empty.
- When given a Jait chat ID, use `chat.traces` or `session.search` and discover those tools if needed. Follow the linked chat lookup procedure.
- Before opening a PR, run lint, typecheck, and tests, plus E2E checks for UI behavior changes.

## Release & Deployment

On Linux, reuse the managed Rust gateway. Never start a second server on another port or database. Keep the active service running unless the user authorizes a switch or restart.

Use `node scripts/release.mjs` for every [public version bump](docs/releasing.md). Use `bun run deploy:local` for [verified local deployment](docs/local-deployment.md).
