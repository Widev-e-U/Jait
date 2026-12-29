# Live Plan Run worker checks

The proposal was strictly validated before implementation in execution `9e590492-d06b-4347-a168-6d254bd1b347` on terminal `term-01a2bdd8-ac17-7214-b654-2ee7a0cc5085`. Formatting, whitespace and strict validation passed again in execution `7e06facf-36c1-45a0-b8e7-1ec8715ad043`.

The dispatch transaction checks the original worker selection against the owning account's current saved profile before provider admission, attempt creation and worktree allocation. A missing, foreign, paused or changed profile leaves the candidate unclaimed. The scan can consider other candidates. The retry path checks the same worker binding before writing any inspection decision or run state. The existing failure decision remains available to the owner.

The dispatcher and owner resume share the existing frozen-profile comparison that the execution and settlement paths already use. The task comparison does not enumerate profiles outside the run owner and returns a generic conflict when retry is unavailable. The new guards do not substitute a different worker or modify the profile.

The focused Plan Run, team stop and Thread recovery batch passed all 37 tests in execution `7d3d015a-9a72-44f8-84cd-815237e6dca0` on terminal `term-01a2bdd8-ac17-7214-b654-2ee7a0cc5085`.

The [batch log](../../../.jait/artifacts/gateway-rust/bible-team-stop-plan-worker-jVIpnw.log) records the scheduler refusing paused, changed, foreign and missing workers without creating their attempt, claiming an independent task, and holding the dependent task until the restored worker's attempt passes. The resume regression verifies that a foreign owner cannot act and a refused retry leaves the interrupted run intact. It verifies both the authorized retry after restoration and the authorized failure decision while the worker is paused.

The restored-profile check invokes the scheduler's claim entry point directly. A subsequent inspection found that the idle application worker has no wake on a successful profile save. The [profile pause OpenSpec](../preserve-plan-worker-pause/proposal.md) covers the wake so a restored worker can pick up existing ready tasks without another action.
