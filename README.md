<p align="center">
  <img src="docs/icon.svg" width="96" alt="Jait logo" />
</p>

# Jait

**Your personal Agent harness.**

Jait — Just Another Intelligent Tool — is a local-first agent harness you run yourself. It connects the model of your choice to real tools — terminals, SSH, filesystem, browser, scheduling, memory, messaging, and more — with live output and consent controls, across web, desktop, and mobile. Use it for coding, automation, research, home and homelab management, network and security work, or anything else you want an agent to help with.

Security is one of the things Jait can do, not what Jait is. Network discovery and scoped assessment tooling ship as one capability among many; see the [vision](docs/vision.md) and [security roadmap](docs/security-roadmap.md). The existing network scan is discovery, not a comprehensive vulnerability assessment.

New here, or comparing agent projects? See [**What is Jait?**](docs/what-is-jait.md) for a capability summary and what Jait is not.

> This is an early open-source project. Expect rough edges, and help us shape a general-purpose, user-controlled agent harness.

<p align="center">
  <a href="https://github.com/Widev-e-U/Jait/actions/workflows/ci.yml?branch=main"><img src="https://img.shields.io/github/actions/workflow/status/Widev-e-U/Jait/ci.yml?branch=main&label=typecheck&style=for-the-badge" alt="Typecheck"></a>
  <a href="https://github.com/Widev-e-U/Jait/releases/latest"><img src="https://img.shields.io/github/v/release/Widev-e-U/Jait?style=for-the-badge" alt="Latest release"></a>
  <a href="https://discord.gg/aqVPr2Jb"><img src="https://img.shields.io/discord/1485222899873747104?label=Discord&logo=discord&logoColor=white&color=5865F2&style=for-the-badge" alt="Discord"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg?style=for-the-badge" alt="MIT License"></a>
  <a href="https://jait.dev"><img src="https://img.shields.io/badge/Website-jait.dev-00c4b4?style=for-the-badge" alt="Website"></a>
</p>

---

## Why Jait

Jait brings agent capabilities and practical action into one visible workflow:

- **Work in your environment** — run terminals, edit files, drive a browser, reach machines over SSH, and use tools through your own gateway and trusted nodes.
- **Use the model you choose** — CLI engines or API/local providers help plan and carry out your work. Cloud providers receive the context sent to them; use a local provider when that context must stay local.
- **Keep operator control** — live tool output, consent controls, durable sessions, and scheduled work support review and follow-through across devices.
- **Do a lot with one harness** — coding, automation, scheduling, memory, messaging, and network and security assessment (bounded scans, evidence-backed findings, before/after verification) share the same sessions, tools, and consent model.

---

## Install

### Option A — npm (recommended)

```bash
npm install -g @jait/gateway
jait
```

On Linux with systemd, choose **Gateway** to run Jait on this machine and open terminal chat. Create the first account, sign in with an existing account, or paste a Jait access token. To connect a model provider or CLI engine, open **Settings → API** in the [local web app](http://127.0.0.1:8000/settings?tab=api).

Choose **Node** to connect this computer to a gateway you already have. Approve the device, then review the folder where you launched Jait. Jait saves the gateway, sign-in, and your choice of how long to stay connected.

- **Single chat session** disconnects the node when you leave terminal chat. This is the default.
- **Run in the background** keeps one connection open after you quit or close the terminal. Open the same project in web chat to continue working, or start a new chat there. The computer must be awake and online. The node reconnects after network interruptions.

Type `/settings` in terminal chat to change how long the node stays connected. Use ↑ and ↓ to highlight a choice, Enter to apply it, or Esc to close. The check mark shows the saved choice. **Folder access** lets you remember this folder or limit it to the current session. You can also choose a provider, model, reasoning effort and chat mode here.

Use `/settings node background` or `/settings node session` for a direct switch. Outside chat, run `jait settings` to choose a mode or `jait node status` to check the connection and automatic startup. Use `jait node stop` to turn off background access without removing the pairing. Signing out with `jait logout` also stops background access.

Only folders you choose to remember stay available to project chat after the terminal closes. A one-time grant ends with that terminal. Use `/trust` to change the current folder's saved trust. Web project chat uses **Jait** or **Auto** with supervised tools. File changes and commands still require your approval. Device permissions in **Settings → Nodes** remain separate.

In a project chat, open **Files** to browse the paired folder and preview text. The panel is read-only. Ask Jait in chat to make changes and review each proposed write. If the folder becomes unavailable, run `jait node status` on that device and check `/trust` in the folder. Then open **Files** again.

Background startup runs as your user through Linux systemd, macOS LaunchAgents, or Windows sign-in. On Linux without a user service Jait uses desktop autostart when available. On a headless system without either, the node stays running after terminal exit but you need to run `jait` again after logout or restart.

Use `jait node` for a dedicated node connection or `jait setup` to choose between Gateway and Node again. To host a gateway on systems without a systemd user service, run `jait start --foreground` in one terminal and `jait` in another.

### Option B — Desktop app

Download the latest installer from [**GitHub Releases**](https://github.com/Widev-e-U/Jait/releases/latest):

| Platform | File |
|----------|------|
| Windows  | `Jait_*_x64-setup.exe` |

The desktop app ships for Windows and bundles the gateway + web UI in one window. A Capacitor-based Android client lives under `apps/mobile` for building from source.

### Option C — From source

```bash
git clone https://github.com/Widev-e-U/Jait
cd Jait
bun install --frozen-lockfile
cp .env.example .env        # edit with your API key
bun run dev
```

### Connect a headless node to an existing gateway

Install Node.js 22.18 or later on the Linux or Windows machine you want to add. Linux needs Python 3, Make, and a C++ compiler to build the terminal dependency. On Debian or Ubuntu, install them with `sudo apt install python3 build-essential`.

In a terminal, run the following commands.

```sh
npm install -g @jait/gateway
jait node
```

Enter your gateway URL and sign in with your gateway username and password or a Jait access token. Jait hides passwords and tokens as you type. You can also pass the URL and an optional device name when you start the command.

```sh
jait node https://gateway.example.com --name "Workshop PC"
```

Use HTTPS for remote gateways. A bare hostname defaults to HTTPS. For a gateway on the same machine, you can use `http://localhost:8000`.

Find the connected device in **Network → Jait nodes**. Open **Settings → Nodes** to grant the capabilities you need and save your changes. New nodes start with all capabilities denied.

Run `jait node --background` to keep the node connected without an open terminal. Use `jait node --foreground` to disable background startup and disconnect with Ctrl+C. Run `jait node` again to reuse the saved gateway, device name, and mode. Use `jait node --pair` if the device credential was revoked.

For unattended pairing, pass the gateway URL as an argument or set `JAIT_PRIMARY_GATEWAY`. Supply a gateway access token through `JAIT_PRIMARY_TOKEN`. Later runs use the saved node credential.

### Read the network map

Open **Network** and select a machine to see how Jait can reach it. **Inspect resource** searches by name, address or access method, including containers inside collapsed groups.

- **Jait node** means the device is connected and supports at least one action you’ve allowed. Select it to see which actions are available.
- **Recent SSH** shows when a login succeeded and which port it used. An enrolled machine’s health check counts for up to two minutes. A successful SSH command from Network deployment counts for up to 15 minutes. A later login can still fail.
- **SSH unverified** means the port responded but Jait has no recent login confirmation. **Offline** means the device disconnected.

The map refreshes every 30 seconds while visible. Opening it starts no scan or SSH connection. **Discover devices** and **Rescan network** take you to [Service inventory](docs/security-service-checks.md), where you choose and authorize the targets.

---

## Configuration

Jait reads configuration from (first found wins):

1. `--env /path/to/.env` flag
2. `./.env` (current directory)
3. `~/.jait/.env` (created automatically, persists across updates)
4. Shell environment variables

### Minimal setup

The only thing you *need* is an LLM provider — or a CLI engine on your PATH:

```bash
# OpenAI (or any OpenAI-compatible API)
OPENAI_API_KEY=sk-...

# Or fully local inference
# LLM_PROVIDER=ollama
# OLLAMA_MODEL=llama3
```

### Common options

```bash
PORT=8000                  # HTTP port (default: 8000)
HOST=0.0.0.0               # Bind address (default: 0.0.0.0)
JWT_SECRET=change-me       # Auth secret (auto-generated if not set)
```

### Global agent instructions

Jait reads `~/.jait/SOUL.md` when building provider system prompts — durable user-level instructions that apply across projects and providers. Set `JAIT_SOUL_PATH` or `JAIT_GLOBAL_INSTRUCTIONS_PATH` to use a different file. Token-bounded; ignored when missing or empty.

### All provider options

See [`.env.example`](.env.example) for the full list, including:
- **OpenAI** / **Ollama** / **OpenRouter** — primary LLM
- **Brave**, **Perplexity**, **xAI Grok**, **Gemini**, **Moonshot** — web search
- **Faster Whisper** — local speech-to-text

---

## Run in the background

### Any platform (Windows, macOS, Linux)

```bash
npm install -g @jait/gateway

jait start                  # install/start the supervised service (Linux systemd)
jait status                 # check health
jait stop                   # stop
```

View service logs with `jait daemon logs`. For development, containers, Windows,
or macOS, use `jait start --foreground` and keep the process running.

### Linux server (systemd)

On Linux, `jait start` uses systemd and installs the user service on first start.
It enables auto-start on boot and automatic restart after exit. You can also
configure the service explicitly:

```bash
npm install -g @jait/gateway

# Optional: pre-configure your API key
mkdir -p ~/.jait
echo 'OPENAI_API_KEY=sk-...' > ~/.jait/.env

# Install as a systemd user service (auto-starts on boot)
jait daemon install
jait daemon start
```

Now open `http://your-server:8000` from any browser on your network.

Other daemon commands:

```bash
jait daemon status      # health check
jait daemon logs        # tail logs
jait daemon restart     # restart after config change
jait daemon stop        # stop
jait daemon uninstall   # remove service
```

### Update on the server

```bash
jait update
```

This installs the latest gateway and automatically restarts gateways managed by `jait start` or `jait daemon`. To install a specific release, run `jait update 0.1.877`. You can also trigger the update from the web UI: **Settings → Check for updates → Apply**.

---

## CLI reference

```
jait                       Set up Jait or open terminal chat
jait setup                 Choose Gateway or Node again
jait start                 Install/start the supervised service (Linux systemd)
jait start --foreground    Run directly for development or containers
jait settings              Choose how long a paired node stays connected
jait node [gateway-url]    Connect this machine to an existing gateway
jait node --background     Keep the node online after the terminal exits
jait node --foreground     Disable background startup and connect until Ctrl+C
jait node status           Check the node connection and startup mode
jait node stop             Stop the background node and return to single sessions
jait stop                  Stop the background gateway
jait status                Check if the gateway is running
jait doctor                Run local diagnostics
jait update [version]      Update the gateway (default: latest)
jait reset                 Wipe all data (~/.jait) — double confirmation
jait --port 9000           Custom port
jait --host 127.0.0.1      Bind to localhost only
jait --env /path/to/.env   Explicit env file
jait --version             Show version
jait --help                Show help

jait daemon install        Install systemd user service (Linux only)
jait daemon start|stop|restart|status|logs|uninstall
```

The `stop`, `status`, `doctor`, and `start --foreground` commands work on **all platforms**
(Windows, macOS, Linux). Plain `start` and the `daemon` commands require Linux systemd.
If the systemd user manager is unavailable, `start` reports an error and directs you
to `start --foreground`; it never silently starts an unsupervised background process.
An existing service keeps its configuration. To change its port, host, or env file,
run `jait daemon install` with the desired flags, then `jait daemon restart`.

### Terminal chat

Run `jait` in an interactive terminal and choose **Gateway** or **Node** on first use. Sign in with an account or access token, then approve the current folder. While you chat, Jait can read files in the approved folder and send their contents to your configured model providers. Jait uses your saved username when you sign in again. `jait --session <id>` resumes a chat in the approved folder. For scripts and piped prompts, set `JAIT_ACCESS_TOKEN` and use `jait --gateway-url <url>`. The standalone source client `bun packages/cli/src/index.ts` also uses `JAIT_ACCESS_TOKEN`.

The interactive terminal uses [Pi’s TUI library](https://github.com/earendil-works/pi/tree/main/packages/tui) for the multiline editor, slash picker, and streaming Markdown. Type `/` to open command suggestions and press Tab to complete commands and enabled skill names. Use `/help` for the command list, `/skills` to refresh available skills, `/session` to show the current ID, `/new` to start a chat, and `/resume <id>` to switch sessions. Use `/provider [id|--default]` and `/model [id|--default]` to inspect or change your overrides. Invoke a skill with `/skill-name [prompt]`. Use `/skill <slug> [prompt]` when a skill shares its name with a terminal command. Use `/exit` or `/quit` to leave.

Open the session in Jait to respond to approval requests or questions. Press Esc or Ctrl+C during a turn to request cancellation. With piped prompts, answers go to stdout and command output goes to stderr. Use `jait start --foreground` to run the gateway directly. Bare `jait` also starts the gateway when run without an interactive terminal for compatibility with existing services.

---

## Current capabilities

**120+ built-in tools**, grouped by what they give the agent:

| Group | Tools |
|-------|-------|
| **Development** | Terminal (PTY), filesystem read/write/diff with backup & restore, code graph, architecture tools, project editor, repo proposals, live app preview |
| **Web & research** | Playwright browser control, web search (Brave/Perplexity/Grok/Gemini/Moonshot), session & chat-trace search, web fetch |
| **Machine control** | OS control, computer use (screen/mouse/keyboard), screenshots, SSH & network tools, Windows VM sandbox |
| **Life & comms** | Email, calendar, Home Assistant, channel messaging (Telegram/WhatsApp), voice, mobile push |
| **Agent brain** | Semantic memory, reminders, cron jobs, swarm sub-agents & mailboxes, MCP bridge, skills, decision model, user questions |

### Agents, not just chat

- **Manager mode** — delegate a goal; a manager thread spawns specialist sub-agents that work in parallel with their own transcripts and tool calls.
- **Engine swapping** — any sub-agent can run on an ACP engine (Claude Code, Codex, …) or on Jait's HTTP backends; transcripts render identically either way.
- **Device hopping** — sessions, memory, and scheduled jobs live on the gateway. Start on desktop, continue from phone or watch.
- **Consent controls** — sensitive actions require your approve/reject before they run, on whichever device you're on.

---

## Project structure

```
packages/
  gateway/    Fastify server, 120+ tools, surfaces, scheduler, memory, SQLite DB
  shared/     Shared schemas, constants, and domain types
  api-client/ Typed API client for apps
  cli/        Service-oriented CLI (setup, start/stop, doctor, resources)
  screen-share/ Screen-share service primitives
  tui-shared/ Shared terminal-UI primitives
apps/
  web/        Vite + React frontend (bundled into gateway on publish)
  desktop/    Rust + Tauri desktop shell
  mobile/     Capacitor mobile client
```

The codebase is ~200k lines of strict TypeScript across **350+ test files**, shipped in 870+ releases so far.

---

## Development

```bash
bun install --frozen-lockfile
bun run dev          # start all packages in dev mode
bun run build        # production build
bun run typecheck    # strict TypeScript checks
bun run test         # run Vitest tests
bun run lint         # oxlint
bun run healthcheck  # release guard, typecheck, build, test, lint
```

### Running tests

```bash
bun run test                        # unit & integration
bun run test:e2e                    # Playwright E2E (starts an isolated dev stack)
```

Install the E2E dependencies with `npm --prefix tests/e2e ci` first. The E2E
runner installs the Playwright browser revision it needs under
`.jait/artifacts/e2e-browsers` (or `PLAYWRIGHT_BROWSERS_PATH` if set). Browser
system libraries still need to be installed on the host. For the test process
only, absent `pi` and `muse` commands are replaced by version-probe stubs;
set `JAIT_E2E_NO_STUB_PROVIDER_CLI=1` to use the host as-is. The stubs cannot
run an agent. Set `PLAYWRIGHT_ALL_BROWSERS=1` for the full browser matrix.

---

## Windows VM sandbox

Jait can spin up a full Windows VM (Windows 11) inside a container using
[`dockurr/windows`](https://github.com/dockur/windows) for browser testing on
Windows. The VM is accelerated with KVM and exposes both an RDP endpoint
(port 3389) and a web viewer (port 8006).

Requirements: a Linux host with KVM (`/dev/kvm`), at least 8 GB free RAM and
~32 GB free disk.

### Build the image

```bash
docker build -t jait/windows-sandbox:latest -f docker/Dockerfile.windows-sandbox docker
```

### Standalone testing (docker compose)

```bash
docker compose -f docker/docker-compose.windows-sandbox.yml up -d
```

- Web viewer: http://localhost:8006
- RDP: `localhost:3389` (user `Docker`, password `admin`)
- The Windows disk image persists in `docker/windows-sandbox-storage/`; delete
  that folder to reset the VM.

### From the gateway

`SandboxManager.startWindowsSandbox()` starts a sandboxed VM and returns the
RDP/web-viewer ports plus a `browserId`. The VM disk is stored under
`$JAIT_WINDOWS_SANDBOX_STORAGE` (default: the OS temp dir) and is removed with
`stopWindowsSandbox(name, { removeStorage: true })`.

---

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines. In short:

- Use Conventional Commits (`feat:`, `fix:`, `chore:`)
- Run `bun run typecheck && bun run test` before opening a PR
- Keep PRs focused and small

## Security

See [SECURITY.md](SECURITY.md) for reporting vulnerabilities.

## License

[MIT](LICENSE)
