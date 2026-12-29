## Why

A projectless team assignment can keep generating against a superseded persona until the provider returns or the request times out. The existing final authorization check prevents a stale reply from being saved.

## What Changes

Cancel the in-flight provider request when the current assignment or its handoff authority no longer matches the original claim. Continue checking both under the existing transaction before saving the reply.

## Impact

- Affected code is the Rust projectless team worker.
- Affected verification covers stale and current assignments with a loopback provider in the offline binary harness.
