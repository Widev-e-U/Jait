## Why

Repeated gateway checks spend several minutes rebuilding registry libraries when a new snapshot name is chosen for every edit. Node sign-in and prompt changes also require more compilation than their focused tests need.

## What Changes

- Let repeated matrix refreshes use the same named snapshot as the frozen validator. Report how many Cargo outputs the run actually reused.
- Keep metadata checks independent when the artifact helper has already selected the checkout's exact compiler guard.
- Compare local sccache with an uncached build in separate, disposable source copies.
- Give node command parsing and sign-in, and prompt resolution and assets, independent workspace packages with focused tests.

## Impact

Local build tools, the Rust workspace, source mappings and verification guidance change. The gateway command, prompt API, native coverage decisions and deployment stay unchanged.
