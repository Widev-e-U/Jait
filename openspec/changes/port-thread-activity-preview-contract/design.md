## Context

The shared TypeScript contract declares `detailsDeferred?: boolean`. Both gateways can emit `detailsDeferred: true` for activities whose full details are deferred. The typed Rust wire representation currently has no field for it.

## Decision

Use the wire module's existing `OptionalField<bool>` with Serde's camel-case field naming. A missing marker remains omitted, a boolean round trips unchanged, and an explicit null or another JSON type fails typed decoding.
