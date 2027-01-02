# Documentation

Public project documentation for Jait lives primarily in the repository root and the files in this directory.

## Start Here

- [Rust gateway migration matrix](gateway-rust-matrix.md) · [Searchable offline report](gateway-rust-matrix.html) — interface gaps, component coverage and improvement log
  Run `node packages/gateway-rust/tooling/matrix-server.mjs` and [open the local matrix](http://127.0.0.1:4189/). Refresh after each regeneration.
- [README.md](../README.md)
- [what-is-jait.md](what-is-jait.md) — capability summary and what Jait is not
- [vision.md](vision.md)
- [Local camera analysis](local-camera-vision.md) — device selection, YOLO setup, consent and validation
- [Agent machines](agent-machines.md) — run approved tasks on paired devices, SSH hosts and the gateway
- [Saved agent responsibilities](agent-autonomy.md) — opt-in setup, team access and implementation limits
- [channel-assistant.md](channel-assistant.md) — Jait over a messenger: continuity, reminders, model fallback
- [security-roadmap.md](security-roadmap.md) — security tools, implementation plan, and owned-network pilot
- [jait.dev](https://jait.dev) — website (maintained in its own repository)
- [OpenID Connect single sign-on](openid-connect.md)
- [CONTRIBUTING.md](../CONTRIBUTING.md)
- [SECURITY.md](../SECURITY.md)

## Working on Jait

- [Jait UI standard](ui-standard.md) — shared visual, interaction, and accessibility rules
- [System Map](map/AGENTS.md) — find the owning code and downstream effects by task
- [Tracked terminal commands](terminal-execution.md) — initial wait, deadline, inspection, and cancellation
- [Public releases](releasing.md) — automated version bump and publishing
- [Verified local deployment](local-deployment.md) — verification, activation, and rollback

## Why So Small

This directory intentionally stays minimal.

Public docs should help someone:

- understand what Jait is
- install or run it
- contribute safely
- evaluate its design direction

Internal sprint notes, planning docs, audits, and status trackers are removed instead of being left stale.
