## Context

The previous deployment spent 712.53 seconds queued before starting a release build.

## Goals / Non-Goals

Reuse compiler work between local deployments. Keep queue admission and activation checks intact.

## Decisions

Apply CARGO_INCREMENTAL=1 after inherited variables. Prefer debug for iteration and allow explicit release for runtime optimization.

## Risks / Trade-offs

Debug can run slower. Changing profiles requires warming a separate cache.
