# Contributing

## Setup

Run commands from the repository root.

```bash
bun install --frozen-lockfile
cp .env.example .env
bun run dev
```

Keep secrets, local `.env` files, and private infrastructure details out of commits.

## Build and verification

| Command | Purpose |
| --- | --- |
| `bun run build` | Build all workspaces. |
| `bun run build:local` | Preferred production build in a Jait terminal on Linux with systemd. The transient scope has a 6 GiB soft and 8 GiB hard memory limit, a 6 GiB Node heap, and a 10-minute timeout. Terminal defaults resume on exit. |
| `bun run typecheck` | Run strict TypeScript checks. |
| `bun run test` | Run client and shared library tests with Vitest. |
| `bun run lint` | Run Oxlint and React Hooks checks. |
| `bun run healthcheck` | Run the release and artifact guards, typecheck, build, tests, and lint in CI order. |
| `bun run setup:e2e` | Prepare a fresh checkout for Playwright. On Debian or Ubuntu, missing Chromium libraries can be extracted into `.jait/artifacts/` without sudo. |
| `node packages/gateway-rust/run.mjs test --lib` | Run Rust gateway library tests. |
| `bun run test:e2e` | Build the Rust gateway first with `bun run build:gateway:rust` on an isolated test host. Run the standard single-worker Playwright suite, including API-backed tests. |
| `bun run test:e2e:ui` | Run the isolated frontend-only UI fixture suite with two workers. Use `--workers=1` to compare timings. |

Use a temporary 6 GiB high / 8 GiB max terminal memory budget for two-worker UI checks and production builds, then restore the default. The default terminal throttles at 1.5 GiB and caps memory at 2 GiB. The UI suite has peaked at 3.3 GiB. Node heap settings and cgroup limits are separate controls.

## Code and pull requests

Follow the [Jait UI standard](docs/ui-standard.md) for frontend changes.

- Use strict TypeScript with ES modules, two-space indentation, and the package's existing quote style.
- Use kebab-case for modules, PascalCase for React component files and exports, and descriptive names. Reuse shared contracts from `packages/shared`.
- Use the [shared shadcn/Radix tooltip](apps/web/src/components/ui/tooltip.tsx) for web tooltips. Keep accessible names, image alt text, and iframe titles for their accessibility roles. Use the tooltip component for hover text in place of native `title` tooltips or image `alt` text.
- Add tests for new tools, routes, schemas, and regression fixes. Colocate unit tests as `*.test.ts` under `packages/*/src` or `apps/*/src` and put Playwright specs in `tests/e2e/*.spec.ts`.
- Before opening a PR, run lint, typecheck, and unit/integration tests. Run E2E checks for UI behavior changes. Follow the [artifact rules](docs/artifact-retention.md#artifact-paths-and-screenshots) for test output.
- Keep commits focused and use Conventional Commit subjects such as `feat: ...` or `fix(gateway): ...`. Include a concise summary, the linked issue when applicable, test evidence, and screenshots or GIFs for UI changes in the PR. Call out changes to configuration, environment variables, or database migrations.

## Looking up a Jait chat

For a supplied chat or session ID, use `chat.traces` (`mcp__jait.chat_traces`) for exact persisted messages and `session.search` (`mcp__jait.session_search`) to search previous messages or thread activity. If the tools are hidden, discover them before asking the user to repeat context. `memory.search` covers saved memories and reminders. Only chat lookup can establish whether a chat exists.

## Live previews

1. Start with the project's normal development command, usually `bun run dev` from the root. Reuse an existing development server when possible so edits appear live. If the root command does not expose a usable frontend, use the app-specific frontend command. For a required port override, choose a free port and pass it explicitly.
2. Verify the actual host, port, and rendered UI before attaching the preview. Attach to the main user-facing web frontend. If several plausible frontends are running, take the best match and tell the user which targets you found and why you chose it. If the project has no web frontend, tell the user and leave preview unattached.

## Containers and worktree copies

- Run Linux containers with the invoking host user's UID/GID and a writable home directory when they write to project or worktree bind mounts. Perform root setup in the image or container-owned storage with any project mounts read-only, then export results as the host user. This also applies to Rust/Tauri cross-compilation and dependency installation.
- Respect Git ignore rules, including nested rules, when making managed worktree copies. Skip dependency caches, build outputs, and scratch mirrors.
