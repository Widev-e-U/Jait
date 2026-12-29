## Approach

Use the existing system Git copy and expose its local pack helpers by name only where required. Restrict command selection to the exact suite and test. Match each simulator to its source bytes and a fixed fixture directory. Keep generated commit IDs and the pull request marker under private storage. The Git simulator redirects the single test repository to the local bare fixture. The command keeps real Git checks and never contacts a forge.

## Alternatives and risks

Do not grant execute permission on writable mounts. Preserve case-specific responses and reject unknown forge operations. Verify the pinned commands in isolation before running the original binary tests. Keep all existing tests and review fingerprints until fresh evidence is available.
