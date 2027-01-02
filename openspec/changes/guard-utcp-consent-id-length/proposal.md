## Why

The retired manual tool shortens a derived identifier to 64 characters. In a disconnected replay, two different longer names both replaced the same owner's existing manual. The Rust staging code accepts identifiers directly and has no length check. A name in a consent request must identify exactly one target across both representations.

## What Changes

Reject proposed identifiers longer than 64 characters before reading the manual file or requesting consent. Keep a valid identifier at the limit unchanged.

## Impact

Only staging for a plain manual changes. Existing saved entries, listing, network policy and tool registration are unchanged. Public manual writes stay disabled.
