## Approach
Derive TMPDIR from the canonical fixture directory's parent. This keeps private UUID workspaces outside the simulated project and avoids inheriting arbitrary host paths. The gateway still creates each workspace with private permissions and removes it on drop.

## Risks and rollback
Keep the read-only root, restricted mounts and disabled network. Revert the test environment entry if fixture isolation regresses.
