## Why

A gateway reset during an availability check can leave the old result cached for another minute. A forced read can join that same check.

## What Changes

- Give explicit gateway model resets a separate cache operation that prevents an earlier availability result from being published after reset.
- Preserve ordinary invalidation, account isolation and the existing authentication policy.

## Impact

The shared provider snapshot and the gateway registry runtime are affected. No route, credential storage, command authorization or deployment changes are needed.
