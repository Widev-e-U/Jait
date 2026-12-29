## Why

Repeated unsuccessful completion reviews can pause a Rust goal while its turn completion alert is suppressed. The reference gateway tells the owner when this happens. Preserve that existing notification behavior under decisions 16, 24 and 30.

## What Changes

- Publish the existing goal attention notification when the owning turn settles with a fresh verification retry pause.
- Suppress stale or unauthorized delivery using the saved goal and chat state.

## Impact

Rust goal-turn settlement and the existing chat attention notification. The alert uses the current notification routing and read-state synchronization.
