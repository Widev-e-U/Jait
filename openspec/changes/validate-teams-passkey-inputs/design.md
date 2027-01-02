## Context

The reference request uses a strict object with a UTC datetime and an optional UUID. Generic RFC 3339 and UUID parsers accept additional representations. Repeated keys can also be lost when JSON is converted to a map.

## Decisions

Deserialize into a strict request type. Reject duplicate keys, unknown fields, null references and non-string values. Use the reference format for valid calendar dates, time components and UUIDs. Preserve the original timestamp and identifier strings for exact lookup. Keep the existing size bound and error envelope.

## Evidence

Replay the unchanged reference handler through the local HTTP library with synthetic authentication and sign-in state. Check matching input decisions, ambiguous duplicates and cache behavior against the isolated Rust binary. Also rerun the pre-existing bridge test unchanged. Only additional tested privacy or validation protections can earn comparative credit.
