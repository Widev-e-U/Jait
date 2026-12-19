# Desktop gateway hosting

Implemented for the Tauri shell. The Windows release pipeline bundles the gateway and Node runtime. Existing remote clients retain their connection behavior until the user explicitly selects a hosting mode.

## User flow

First-launch setup, the unavailable-gateway screen, and Settings → General → Gateway connection provide two choices:

- **Host on this computer** starts the bundled gateway. The default endpoint is `http://127.0.0.1:18000`; the port is configurable.
- **Connect to an existing gateway** checks and saves the server URL. This is the choice for an existing Linux gateway.

**Allow other devices to connect** changes the bind address from loopback to all IPv4 interfaces. Other devices use the host's reachable network address and configured port, then sign in and receive the existing node permissions. Firewall/network reachability remains controlled by the host's OS and network.

Applying a choice restarts the desktop shell so HTTP, WebSocket, authentication, and boot state switch together. Credentials from a different gateway are cleared before saving the new native configuration. Gateway polling does not overwrite configuration that the user is editing.

Closing the main window keeps the gateway in the tray. Explicit Quit and desktop updates stop the owned process. The existing launch-at-login setting also starts the selected local gateway. Hosting requires the machine to remain awake and the desktop process to remain running; it is not a service that survives logout.

## Ownership and storage

`gateway_host.rs` owns the child, waits for its private stdout readiness message, and bounds automatic crash restarts to three attempts per configuration/application lifetime. It does not adopt or terminate unrelated listeners. Startup failures and the last 100 log lines are shown in the UI. Logs are bounded in memory, not persisted across app restarts.

The child receives shutdown through stdin. EOF also shuts it down when its parent disappears. Windows places the gateway in a Job Object with kill-on-close so descendants are contained; normal Unix shutdown also cleans up the process group. Graceful shutdown has a forced-termination deadline.

Native hosting commands are restricted to the bundled main webview by a dedicated local capability and a native URL/window check. Remote pages and detached project windows cannot invoke them.

Configuration lives at `<Tauri app-data>/gateway-host/hosting.json`. Gateway-owned state lives in its `state/` subdirectory, including its database, signing secrets, memory, managed worktrees, provider accounts, plugins, and global skills. The private entrypoint uses an exclusive PID file to prevent concurrent ownership. State survives application updates and mode changes.

`JAIT_STATE_DIR` provides an absolute gateway-state directory without changing the OS home directory or provider CLI profiles. Without it, existing server paths remain under `~/.jait`. No database schema migration is introduced. `JAIT_DESKTOP_HOST=1` marks the desktop-owned entrypoint; gateway.redeploy directs users to desktop updates instead of spawning an unmanaged replacement.

Each gateway owns its own chats, accounts, settings, and node connections. Selecting a different gateway does not migrate these. Data transfer, gateway election, automatic failover, and phone/browser hosting are separate features.

## Distribution

`packages/gateway/scripts/package-desktop.mjs` stages the installed production dependency graph after a frozen-lockfile install. It copies the executing Node binary, keeps optional native packages for its OS, architecture, and C runtime, and includes only the matching `node-pty` prebuild without its debugger symbol files. The staged directory has no runtime symlink dependencies:

```
apps/desktop/src-tauri/gateway/
  runtime/node.exe                # node on Unix
  node_modules/@jait/gateway/
  node_modules/...
  manifest.json
```

The release workflow builds and validates this payload on a Windows runner, transfers it as a tar archive to the existing Linux cross-build job, and merges `tauri.gateway.conf.json` when building NSIS. This keeps normal shell development possible before the payload has been generated; a build without the payload reports that hosting is unavailable.

The desktop updater downloads the complete signed installer, including this runtime payload. Local hosting uses the Node runtime shipped with the app. External tools such as Git, provider CLIs, browsers, and optional Python-based graph tooling retain their own installation requirements. Desktop startup does not wait for graph-tool provisioning; failures are reported in its log while the core gateway remains available.

For local packaging on the intended target OS, use Node 22 or newer. `bun run install:desktop` removes only the root and direct workspace `node_modules` directories, installs the web graph without automatic peers, and then restores the gateway runtime peers in a second frozen-install phase. Stop development servers before running it; the separate `tests/e2e/node_modules` tree is not removed.

```sh
bun run install:desktop
bun run --filter @jait/shared build
bun run --filter @jait/screen-share build
bun run --filter @jait/api-client build
bun run --filter @jait/ui-shared build
bun run --filter @jait/gateway build
node packages/gateway/scripts/package-desktop.mjs
node packages/gateway/scripts/smoke-desktop.mjs
```

Build the Tauri installer with `--config tauri.gateway.conf.json --features shell,frontend`. The shipped target remains Windows NSIS; Linux/macOS installer distribution is not added by this change.

## Native Linux development build

The `rust-gateway-host` feature launches the bundled `jait-gateway` in its
private `--desktop-host` mode. It uses the existing desktop database path,
session signing key, hook key and parent pipe protocol. The gateway defaults
to a loopback listener. Choosing **Allow network access** in the desktop setup
passes the explicit network argument to the native host.

Stage a Rust binary and a built web UI from the same checkout. From the
repository root on Linux, after building the web app, run:

```sh
node packages/gateway-rust/run.mjs build --bin jait-gateway
stage="$PWD/.jait/artifacts/desktop-native-gateway"
install -D -m 0755 .jait/artifacts/gateway-rust-target/debug/jait-gateway "$stage/runtime/jait-gateway"
mkdir -p "$stage/web"
cp -r apps/web/dist/. "$stage/web/"
```

From `apps/desktop/src-tauri`, build the Linux development package with
`cargo tauri build --config tauri.native-gateway.conf.json --features shell,frontend,rust-gateway-host --bundles deb`.
The overlay stages the Rust executable and web assets as the desktop gateway
resources. The Windows NSIS release continues to use `tauri.gateway.conf.json`.
Native desktop host locking and secret storage currently require Linux.

The native binary lifecycle test exercises startup, HTTP, stable signing and
hook keys, duplicate host refusal, explicit stop and parent-pipe closure. Run
`node packages/gateway-rust/run.mjs test --test binary_desktop_host` from the
repository root. With the resources staged above, the Tauri supervisor test
uses `JAIT_HOSTING_TEST_RESOURCES="$stage"` and the `rust-gateway-host` feature
to exercise crash recovery and restart against that executable.

## Validation

- Shared/web/gateway contracts and all workspace TypeScript checks.
- Full repository unit suite, plus gateway selection, state-directory, and desktop update ownership regressions.
- Headless Rust tests for validation, persistence, failure reporting, process shutdown, and bounded recovery.
- Real packaged-runtime smoke test: PTY, filesystem watcher, HTTP, SQLite account persistence, stable signing secrets, duplicate ownership rejection, graceful stop, and parent-pipe closure.
- Native supervisor integration against the packaged gateway, including killing and restarting its child. Run the ignored `packaged_runtime_lifecycle` test with `JAIT_HOSTING_TEST_RESOURCES` set to the absolute packaged directory; the release workflow runs it on Windows.
- Playwright tests for local/network selection, credential clearing before switching, startup failure/retry, and remote selection.
- Windows Tauri shell cross-compilation check with `shell,frontend`.

Local runtime/lifecycle execution was verified on Linux. Native Windows runtime tests are wired into release CI; an installed Windows GUI session has not been exercised in this workspace.

## Share a Windows PC for resource jobs

The Windows tray has **Share with Jait** and **Stop sharing this PC**. Sharing starts off after each desktop launch. The tray icon shows an amber sync badge while the first-click `JaitWorker` setup is still running, and a blue sync badge while sharing is on; no badge means sharing is off. Stop sharing denies new work and terminates the dedicated `JaitWorker` WSL distribution, including processes the job launched inside it. The tray and gateway remain connected. Only put Jait work in this distribution. Its checkout and build cache persist between runs.

1. Make sure WSL 2 itself works (`wsl --status` in PowerShell). The first time you click **Share with Jait**, Jait sets up the dedicated `JaitWorker` distribution for you in the background: it installs Ubuntu as `JaitWorker` (this downloads the distro once and can take a few minutes; the tray tooltip shows `Setting up JaitWorker…`), creates an unprivileged `worker` default user without passwordless `sudo`, writes `/etc/wsl.conf` with `[automount] enabled=false`, `[interop] enabled=false` and `appendWindowsPath=false`, restarts the distribution, and verifies the worker checks before turning sharing on. If setup fails, the tray shows the error together with the verification details it collected (effective user, `/etc/wsl.conf`, matching mounts, interop state), and you can click **Share with Jait** again to retry: an existing distribution is verified first and reconfigured only when verification fails. To set up manually instead, run `wsl --install Ubuntu --name JaitWorker`, create the worker user, and apply the same `/etc/wsl.conf` settings.
2. Set up the project's checkout, toolchain and build cache inside the Linux filesystem. Grant the paired desktop's Terminal permission in Jait, then click **Share with Jait** in the Windows tray.
4. Use `resource.worker` with `list` to identify the PC, `start` to run a command and `result` to inspect its outcome. Run one job at a time. Pin the source revision before running verification and record it with the result. Builds can use the PC's CPU and RAM. GPU workloads can use WSL GPU support when the Windows driver, hardware and Linux runtime support them.

To verify your stop switch, start a long test command that spawns a child in `JaitWorker`, click **Stop sharing this PC**, and check that `wsl --list --running` no longer lists `JaitWorker`. The job should report `interrupted`, and a fresh start should be rejected until you share again. A job that already exited keeps its original result.
