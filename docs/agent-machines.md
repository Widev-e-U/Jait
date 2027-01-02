# Run approved work on agent machines

Open **Network → Machines → Add machine**. Jait can use the gateway itself, a paired computer or a machine you reach through Secure Shell (SSH). Each entry maps one project to one existing checkout. When you add a new computer, repeat the setup for that computer. No server name or address is built into Jait.

An address on the Network map, a saved SSH login or a paired node can appear in the picker. You decide which projects may use it and when to enable it. Saving a paused entry makes no connection. Each owner can keep up to 256 entries. A machine used for two projects needs one entry per project.

## Prepare a worker

Use a dedicated, unprivileged account on a computer you administer. Give it an existing project directory it owns, space for temporary copies, and the tools its tasks need. The gateway sends a small Python worker with each request. It needs Python 3 on the command path, Git for disposable checkouts and a normal non-interactive shell. On Windows, select **Windows SSH host** for SSH and make `python` available. Other platforms use `python3`. Windows shells limit command length. For a long build recipe, keep the steps in a reviewed project script and approve the short command that calls it.

The account and operating system are the security boundary. A build can run scripts from the checkout, access other files available to that account and use its network. A temporary copy gives each job a clean working directory. Use a separate machine or a restricted virtual machine for untrusted code. Keep personal files, production credentials and unrelated services out of the account. In particular, work on **This gateway** runs under the gateway account.

Choose one connection per physical worker for consistent reservations. Jait shares busy slots across projects using the same node ID or the same SSH host and port. A DNS alias, a different port or a second transport can look like a different machine.

### Paired node

1. On a Linux worker with the current Jait binary, run `jait-gateway node https://gateway.example --name builder --browser-approval`. Substitute your own trusted gateway URL and a descriptive name. Approve the pairing while signed in to that gateway.
2. Open **Settings → Nodes** and grant **Terminal** to this node. Keep the node command running. It reconnects with its saved device credential.
3. In **Network → Machines**, choose the connected node. A desktop node needs to support one-shot command execution. A device with only file sharing or a screen connection cannot run machine jobs. If the connection or its permissions change while you are adding a machine, close the editor and select it again. A routine reconnect after setup keeps the enrollment. Pairing again with a new credential requires a fresh enrollment.
4. For private administration, use the native Linux node over an encrypted WebSocket connection. Older clients and desktop bridges can run eligible jobs without receiving an administrator password.

For a headless Linux machine that should reconnect after a restart, run `jait-gateway node` under the same account, home and Jait state directory used during pairing. Here is an optional systemd user unit. Adjust the binary path to the installed location and stop the interactive node before switching. The unit needs no password or token.

```ini
[Unit]
Description=Jait paired worker

[Service]
ExecStart=/usr/local/bin/jait-gateway node
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
```

Save the unit as `~/.config/systemd/user/jait-worker.service`. If you choose to enable it, reload the user manager with `systemctl --user daemon-reload` and enable the unit with `systemctl --user enable --now jait-worker.service`. Starting before login also requires the host administrator to allow the account's user manager to run while signed out. The machine recovery setting described below monitors a **system** service, separate from this user unit.

### SSH

The gateway owner can choose **New SSH connection**, a saved account or a host from the map on a Unix gateway with `/usr/bin/ssh`. You can enter a host manually without scanning the network.

1. Enter the host, port and non-root username. Use the same name and port each time.
2. From a trusted console on the destination, read the SSH server's **public** key. On a typical Linux installation, `cut -d' ' -f1,2 /etc/ssh/ssh_host_ed25519_key.pub` prints the two fields to paste into **Verified host public key**. A key fingerprint alone will not work. Never paste a private key.
3. Choose **Gateway SSH key** if a default OpenSSH identity is already usable without a prompt by the gateway account. The dedicated client disables SSH configuration files, forwarding and interactive fallback. Otherwise select **Password**. Type the login password into the private field or explicitly copy the matching saved SSH login.
4. Use **Check health** after enabling. If the host key or login is rejected, check the destination from a trusted console. Automatic checks stop attempting that credential until you review the connection. For a changed host key, forget the old entry and enroll the verified destination again.

### This gateway

Only the gateway owner can choose **This gateway**. The project supplies its own directory. A gateway running as root cannot run the Python worker. For a computer that needs its own dedicated account, connect a worker instead.

## Approve a task

Choose an active project on this gateway, give the entry a name and enter the absolute checkout folder **on the worker**. Symbolic links are rejected. Jait does not transfer your working tree or update the remote checkout.

Under **Approved tasks**, add a name such as `test` and one exact command such as `python3 -m unittest discover`. Select any required tools. Review the project scripts the command runs. Leave passwords out of task definitions and output. Use the same task name on multiple machines when they can do equivalent work. Commands can differ by platform. An entry can have up to 24 tasks and 32 job slots.

For a first check on a Git checkout, create a task named `verify` with the command `git rev-parse HEAD`. After enabling the machine, choose **Check health**. Ask Jait in that project to run `verify` on the machine by name. Compare the returned commit with the one you expect. A different commit means the worker needs an updated checkout before you use it for the build.

Start with one job slot. Set CPU, memory, disk and time budgets per job, then set the amounts the machine must leave free for other work. The time limit includes preparing the checkout. At the 24-hour ceiling, Jait reserves the last 15 seconds for transport and cleanup. **Save paused** lets you review the setup first. Switch on **Enable this machine** and choose **Save and enable** when ready.

To add another worker to the same project, open an existing machine and choose **Reuse tasks and limits**. The new draft starts paused and uses a disposable checkout. Review its task commands and budgets. Select a fresh connection and directory. Passwords, service recovery and permission for one-off commands stay with the original machine. Changing a draft’s destination or project clears private inputs and requires you to choose permissions again. Changing projects also clears the checkout and tasks.

In a chat opened in that project, try asking Jait to “Run the approved test task on an available machine at the current commit and tell me what failed.” The agent can use these tools within the chat's ordinary access and consent rules.

| Tool | What it does |
| --- | --- |
| `machine.list` | Lists this project's enrolled workers, task names, readiness, reservations and recent outcomes. |
| `machine.doctor` | Refreshes the selected worker's health. This call cannot restart a service. |
| `machine.run` | Runs one named task on a suitable worker. Supply `machineId` to require a specific destination and `revision` to require a full Git commit ID. |
| `machine.exec` | Requests a single command on one machine. You must enable one-off requests and approve the exact request each time. |

A shared checkout includes local edits and retains changes. The default disposable checkout copies the worker's current Git commit, excluding uncommitted changes. A revision check verifies the commit. In a shared checkout, uncommitted changes can still affect the run. Changes to a pairing, project or policy invalidate pending approvals. Disabled terminal access and account source restrictions also block execution. Use an explicit, active project chat on the gateway. A paired node can accept approved jobs without gaining the ability to dispatch work to other machines. Team handoffs and assigned project checks have no access to the worker controls.

## Understand capacity and results

- Jait checks enabled machines periodically and backs off after failures. Checks for different projects on the same worker take turns. If automatic login is blocked, three consecutive checks fail or two automatic restarts fail to restore a service, Jait warns your signed-in clients. The warning omits host details. Open **Network → Machines** to see which worker needs attention.
- Scheduling requires a sample less than two minutes old, enough slots and resources, at least 15% free disk after reservations, the required tools and a running protected service if configured. An explicit machine selection never falls back to another destination.
- Budgets guide placement. On Linux, Jait accounts for the visible CPU and memory limits of the worker and its parent control groups. Jobs receive CPU affinity and build parallelism settings. **Require hard CPU and memory limits** needs a working systemd user session with resource controls. The disk guard watches free space on the checkout volume while a job runs. Other writes on that volume can also trip it. Use filesystem quotas when a hard disk limit is essential.
- The worker sets a temporary home, cache, build target, browser profile and download area. Use `JAIT_BROWSER_PROFILE` and `JAIT_DOWNLOADS` in scripts that need them. Put results to keep in `JAIT_ARTIFACTS`. Those files stay on the worker under `.jait/artifacts/machine-results/<job-id>/`. **Recent jobs** shows the result folder when the worker reports saved files. Plan retention for these files separately.
- A task with **Private display** uses a private Xvfb screen on Linux. During that job choose **Watch display** to see periodic images of that virtual screen. Closing the view stops the requests. There is no physical screen capture or remote keyboard control in this view.
- Long jobs return a tracking ID and report completion to the chat. The worker returns the last 24 KiB of combined output with a truncation flag. Machine history stores task names, timing, revisions and outcomes. Chat output can still contain anything a task prints.
- Use **Stop** to request cancellation. **Blocked** means the task never started. **Interrupted** means Jait could not confirm the final outcome. Inspect the machine and its results before rerunning. The gateway holds the reservation to its deadline and never replays the work automatically.
- A worker normally removes its own temporary directory immediately. Health checks revisit abandoned directories after the deadline, while job records remain available. Cleanup checks the recorded job ID, marker and directory. A `.keep` marker preserves the directory. On Linux, cleanup skips a locked workspace and refuses to traverse mounts inside it. History displays the most recent 50 jobs, prioritizing active ones. Records expire after 30 days and older expired entries are trimmed as new work starts.

## Maintenance and credentials

Use a trusted HTTPS connection to the gateway. The machine editor accepts password submissions over HTTPS or local loopback HTTP. It refuses to forward an open form if you switch gateways. Reopen Network after switching. Enter credentials only in the machine editor. Each enrollment has separate encrypted copies for SSH login and optional administrator access. The administrator field takes the password that `sudo` expects for the worker account. Jait rechecks the grant before starting a maintenance command and before answering an SSH login prompt. Task processes never receive those passwords from the worker. Use a narrowly restricted operating-system permission for the maintenance actions you intend to allow. A matching passwordless permission can be used without saving an administrator password.

On supported Linux connections you can enter one protected system unit, such as `worker.service`. Jait blocks work until the unit is active. **Restart a failed service** permits at most two attempts at least ten minutes apart for a unit in the failed state. All of your project entries for that worker and unit share the two attempts. Editing an entry, pausing it or refreshing health does not give it extra attempts. A deliberately stopped unit stays stopped. A health check that finds the service active more than an hour after the last attempt restores the allowance. You can review a manual restart separately. Maintenance waits for job reservations to end.

On Debian or Ubuntu, **Access and maintenance → Install software** offers three package sets. Each installation requires your confirmation and uses the worker's configured package sources. Review the list and any dependencies. You can also prepare the machine yourself. Jait never installs packages merely because a task needs a tool.

| Package set | Packages requested |
| --- | --- |
| Build tools | `python3`, `git`, `ca-certificates`, `build-essential` |
| Rust | `cargo`, `rustc`, `build-essential`, `pkg-config`, `libssl-dev` |
| Virtual display | `xvfb`, `xauth`, `x11-utils`, `fonts-dejavu-core` |

To rotate a password, edit the enrollment and enter the replacement. Blank fields retain existing credentials. **Remove administrator password** clears that copy. **Pause** stops new work, checks and recovery and requests cancellation of active jobs. **Forget machine** removes the mapping and its saved copies. It leaves the original saved SSH login, node pairing, existing files and prior results in place. Resolve interrupted work and clean up retained files before forgetting a machine.
