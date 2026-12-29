# Preserve native memory sources across chats

## Why

[The Bible](../../JAIT-BIBLE.md) requires preserving private and shared boundaries. [Decisions 4 and 12](../define-rust-gateway-product/decisions.md) require retaining evidence when consolidating compatible knowledge. The native chat adapter currently gives the replacement algorithm other chats' entries. Similar wording can transfer an existing ID between chats with different sharing settings, discard a distinct expiration or erase the only reference to the original source.

## What changes

Keep corrections to a native chat's own saved entry. Preserve distinct source records during saves. Show an exact repeated owner preference once in native chat search when its retention matches. Keep the existing search and save shapes, individual management records and per-ID deletion. No migration or reconstruction of lost provenance is proposed.
