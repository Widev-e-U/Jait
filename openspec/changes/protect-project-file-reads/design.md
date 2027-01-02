## Context

The project filesystem router delegates to local and paired handlers after checking the request. Both paths can return early. Successful downloads already specify no-store and are tested for that exact value.

## Decisions

Use the same opt-in response layer as the folder picker to set a default Cache-Control header after dispatch on GET and HEAD only. Never change which handler runs or turn HEAD into a file read. Preserve explicit policies. Keep authorization, path confinement, content checks, download limits and mutation semantics in their existing handlers.

## Evidence

Drive a private temporary project through the isolated Rust binary with owner, other account and anonymous requests. Compare cache behavior with the reference handlers offline. Keep the successful download case as a control. Only independently supported differences qualify for a new comparison.
