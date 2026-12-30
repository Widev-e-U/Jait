## Decisions

The foreground launcher currently owns the only connection and stops it in its cleanup handler. Give opt-in background connections a separate lifetime and reuse them when terminal chat opens again. Use user-level startup where available and independent process lifetime otherwise. Show status and an explicit way to return to a single session. Keep the existing unattended foreground command available.

Use private local state tied to the normalized gateway and node ID. Start from a saved device credential, never an account token in a command, startup file or log. A foreground terminal grants temporary folder access only while attached. Load remembered roots only from the matching trust scope. Keep the node's path checks and cancel operations when a root is withdrawn.

The Rust web handler currently treats a non-local project as unavailable. Resolve eligible paired project ownership and the exact root from the database, then use the existing terminal chat restrictions, provider checks, device grants and dispatch checks. Do not select a device from request JSON or retry a remote request locally. Leave unrelated remote, agent and personal sessions unchanged.

## Risks and verification

Check duplicate launches, closed terminals, stale state, failed registration, revoked access, temporary and remembered trust, and startup removal. Exercise web chat with an owner account, a paired socket and a model fixture. Use isolated state for lifecycle tests and leave the installed gateway and login configuration alone.

The paired-device boundary also applies when a gateway tool explicitly targets a node. Keep the existing per-request approval preview and recheck the device and its grants before dispatch. Ordinary local calls retain their profile.
