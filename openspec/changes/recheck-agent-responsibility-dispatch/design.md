## Dispatch order

The responsibility runner reads local and connector evidence before calling a completion helper shared with team execution and persona self-checks. The helper awaits the database worker for settings. A pause can commit during that wait. Completion and checkpoint checks cannot withdraw an already submitted prompt.

Keep the initial admission check. Separate settings acquisition from provider dispatch so the runner can verify the existing claim and evidence after acquisition. Require the current generation, profile, subscription, note, peers, lease and original evidence using existing checks. Check stop state at handoff. Keep the shared completion behavior for other callers. No database lock may span provider I/O. Preserve monitoring during a running request and the immediate transaction at publication. Revocation after submission cannot undo a provider request.

## Verification

Use a migrated isolated database and a recording provider boundary. Change state while settings are pending and release the wait deterministically. Count submissions and inspect the persisted checkpoint and work state. Cover unchanged work, pause or revocation, expired or superseded claims, changed evidence, cancellation and lookup failure. No live model call, user data or external connection is required.
