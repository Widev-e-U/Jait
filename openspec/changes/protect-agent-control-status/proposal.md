## Why

A cached halt response could show outdated emergency stop status or retain a private reason.

## What Changes

Protect reads of agent control state against storage, including authentication failures.

## Impact

Only the Rust status endpoint and its offline binary regression change. No stop, resume, event or persistence changes.
