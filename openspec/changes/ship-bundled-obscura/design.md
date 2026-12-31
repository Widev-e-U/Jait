## Context

The public browser already has an authenticated control pipe, an RFB viewer and a SOCKS5 relay that checks public destinations. The retired TypeScript gateway could run Chromium directly in headless mode and had a host viewer implementation. Its normal chat live viewer explicitly requested the Docker backend.

## Decisions

- Stage the official rendering release and notices by pinned digest during Linux Rust deployment. Place the bundle next to the executable selected by that deployment. Browsing does not download assets. The frozen deployment source includes the authored click guard through an exception to the compiled JavaScript ignore rule.
- Preserve the existing Obscura adapter. Run it and the engine in a separate mount, process and network namespace using the Linux sandbox helper. Bind only trusted runtime files and the session's private relay and viewer paths. Keep the debugging listener on the isolated loopback. Use a fresh home and drop the sandbox when the gateway closes the lease.
- Keep the existing per-origin consent, public relay, navigation, viewer ownership and private takeover rules. An unavailable or failed native launch cannot fall through to an unisolated process. Explicitly configured legacy browser engines, saved Chromium profile setup and project previews keep their existing launch rules.
