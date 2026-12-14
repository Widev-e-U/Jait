# Remote gateway updates

A paired full gateway running under systemd can opt in to updates from its primary gateway. On the remote machine, set `JAIT_ALLOW_REMOTE_UPDATE=1` in the gateway's systemd environment and restart that service. Its HTTP health endpoint must be enabled; node-only mode is not supported. Configure the appropriate `JAIT_UNIT` when the service is not named `jait-gateway`.

On the primary gateway, grant the paired node the **Update** permission in Settings. Both the node-side opt-in and the primary-side grant are required. To revoke access, remove the grant or remove the environment variable and restart the remote service.

The Network panel can start an update only when the connected node advertises support, the grant is enabled, and npm reports a newer release. Both gateways verify the requested release against npm's current latest version. The remote gateway stages the update and starts the systemd activation controller, which performs the existing health check and rollback. A started update is not yet a confirmed installation: check the node's version after it reconnects. If the connection drops during the request, the outcome is unknown; check the node before retrying.

Older gateways, node-only installations, desktop and mobile clients do not support this remote gateway update path. They must be updated by their own installation method.

## Paired Git inventory during a Rust gateway cutover

A paired device that serves Git inventory needs a build with the `git-inventory`
filesystem operation. The native desktop host and Rust gateway implement that
operation. For a desktop client, use a desktop build containing the handler. For
node-only installations, stage a node build containing the handler through the
original installation method. The systemd remote updater installs the published
npm package. The current [gateway package build](../packages/gateway/package.json)
produces the Node entry point, so that update path still needs a package that
ships the scoped operation.

Before switching the primary, verify each affected installation against a
standalone Rust gateway. After the device reconnects, use a project owned by the
signed-in user with the exact repository root on that device. With the device's
filesystem grant enabled, the project should list its branches and worktrees.
The device checks that the root is canonical and has its own `.git` directory.
The route stays incomplete for legacy clients that only implement raw Git.
