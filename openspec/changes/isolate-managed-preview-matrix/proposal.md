## Why

The mapped managed preview test needs a short Unix socket path and an executable Python protocol fixture absent from the pinned offline image.

## What Changes

Supply a private artifact directory and checked read-only runtime copies only for the exact managed preview case. Preserve the existing fixture, test assertions, deployment and scoring rules.
