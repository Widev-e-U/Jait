## Why

The Question HTTP differential check requires both gateways to expose and resolve an unowned fixture request. Rust excludes such requests from authenticated public listing and cancellation.

## What Changes

Assert both observed behaviors explicitly while retaining complete comparison of the owned requests and their side effects.

## Impact

The contract fixture documents the ownership difference. Production routes and services need no change.
