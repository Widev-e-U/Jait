## Why

A queued manual change must recheck the current gateway owner after taking the document lock. An earlier database read can keep the previous owner visible even when a second connection has committed an ownership transfer.

## What Changes

Require a fresh database view when asking for one-time consent and when validating the private candidate under the document lock. Reject a connection carrying a previous transaction or active read cursor. Keep the public UTCP manual writer unavailable.

## Impact

Only the private Rust staging checks and their tests change. No file publication, network discovery, production data or deployment changes are involved.
