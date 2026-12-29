## Why

The two pull request tests generate command scripts in writable storage. The offline matrix prohibits execution there, and Git also needs local transport helpers for the two disposable repositories.

## What Changes

Use checked read-only commands for each test in the disconnected runner. Keep real commits, conflicts, pushes, owner checks and destination consent. Preserve the existing test flow outside the matrix.

## Impact

Only integration tests, fixtures and the offline runner change. No edits to the live gateway, user repositories, service settings, network policy or coverage rules.
