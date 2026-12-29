## Context

The [failed gateway case](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/report.json) stops at creation. The [mobile route](../../../packages/gateway-rust/src/routes/mobile.rs) checks three filesystem roots. The [scheduler](../../../packages/gateway-rust/src/scheduler/minute.rs) loads named zones from the bundled IANA data. The [reference route](../../../packages/gateway/src/routes/mobile.ts) uses Intl.

## Decision

Keep the bounded character and path checks before lookup. Consult the existing named zone resolver before the existing system fallback. This retains host aliases and accepts scheduler names without system files. Keep the submitted spelling and UTC default. Keep authentication before parsing and time zone validation before any job mutation. Do not extend support to numeric offsets or change the execution clock.

## Verification

Run the original authenticated case in the same isolated environment. Verify the cron, metadata, owner update and foreign lists. Check named zones, aliases, defaults, malformed paths and unknown zones locally. Inspect the write boundary. A successful save does not demonstrate delivery at a future clock transition.
