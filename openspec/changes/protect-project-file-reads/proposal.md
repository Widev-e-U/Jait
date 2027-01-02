## Why

Project reads can return local paths, private files, matching lines or the original text of an edit. A cached reply could outlive access to the project.

## What Changes

Add a private, no-store default to GET and HEAD responses on the project filesystem router. Keep explicit download policy, access checks, status codes, response bytes and non-read methods unchanged.

## Impact

The Rust project router uses the same private read policy as the folder picker. Each has its own binary regression. The managed gateway and reference implementation are unaffected.
