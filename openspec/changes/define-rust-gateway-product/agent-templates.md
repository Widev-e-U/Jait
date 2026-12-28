# Jait agent templates and a lifetime agent for Jait

Proposed opening message for a separate design discussion

We should have reusable Jait agent templates. Start with a lifetime agent for Jait itself that stays with me across restarts, upgrades and device changes. It should proactively tell me what changed, what needs my attention and what it verified. For example, coordinate compatible gateway, desktop, phone and watch updates, respect permissions and active work, defer offline devices, verify installs and roll back safely where supported. Tell me once if my phone needs approval, then close the loop when the watch catches up.

Explore optional templates for gateway reliability and Rust migration readiness, offline sync and conflict recovery, backup and restore checks, and project follow-through on stalled tasks. Keep setup simple. Which responsibilities should be built into one agent, and which deserve their own template? Consider shared state, explicit permissions, quiet hours, deduplication and pausing or retiring an agent. Use openspec/changes/define-rust-gateway-product/decisions.md for context. Start with a design discussion only. Do not activate agents, schedule jobs or change devices.

## A first version to consider

Start with one persistent agent and an optional device update role. Give each update one owner and a shared record of the intended release, device status, last verified result and next step. A restart should resume that work without sending the same alert twice. Keep routine successes in a digest and surface blockers with a specific action.

For example, “Desktop is up to date. Android needs your approval to install. I’ll wait until the phone is verified before updating the watch.”

Add specialist templates only when they need different permissions, schedules or ownership. A reliability agent could report recurring failures against the retirement criteria without approving retirement. A sync agent could preserve both conflicting drafts for review. A recovery agent could test an isolated restore without replacing live data. A project agent could follow up on blocked work without messaging other people on its own.
