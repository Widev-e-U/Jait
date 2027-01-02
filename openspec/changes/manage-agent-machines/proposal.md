## Why

Jait can run commands on specific paired devices and remember individual secrets. Owners with dedicated agent machines need a way to define routine work once, keep capacity for important services and use the same controls when another machine joins.

## What changes

- Show eligible devices and SSH accounts on Network. Require the owner to enroll each destination, map a project to its checkout, choose allowed work and set capacity limits.
- Give agents a small set of tools for discovering workers, checking health, placing approved work and inspecting outcomes. Keep one-off shell commands behind individual consent.
- Use encrypted, revocable, destination-specific credentials. Separate SSH login and narrow administrative actions from normal work. Bind the open editor to its gateway and require HTTPS or a loopback connection for submitting passwords.
- Add health checks, bounded service recovery, private job directories, optional virtual displays, owner observation, cancellation, and cleanup. Provide reproducible setup and operating instructions.
- Keep recovery attempts within one budget per service on a worker even when several projects use it. Recheck cancellation and free disk before launching each job step. Clear grants when an enrollment draft changes destination.
- Stagger checks for projects sharing a worker. Warn the owner when automatic checks require intervention, without exposing credentials, machine names or commands in the alert.
- Cover the native gateway, paired Linux node, shared client contracts and web UI with offline regression checks.

## Impact

Adds Rust-owned SQLite state, API routes, tools, node support and a Network view. Existing terminal targeting, approval, secret input, project permissions and network assessment rules stay in force. No existing machine is opted in. Deployment and provisioning of live hosts are separate owner actions.
