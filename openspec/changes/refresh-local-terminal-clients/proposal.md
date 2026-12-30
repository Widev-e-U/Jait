## Why

A Rust deployment copies the previous terminal bundle and node runner into a new release. The current launcher can then call methods missing from that runner, and the settings menu can lag behind the source even when the new web app and gateway are healthy.

## What Changes

Rebuild terminal chat and the outbound node client from the same frozen source as the gateway during a full local Rust deployment. Check the packaged entry points before activation. Keep backend-only staging and the public package build unchanged.
