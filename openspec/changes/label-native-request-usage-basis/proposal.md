## Why

Decision 12 requires Jait to distinguish estimates, reported usage and unknown cost when explaining what went into a request. Native chat emits a context estimate and separately records provider totals. The context estimate has no explicit basis, and the native usage summary has no explicit cost availability when the provider supplies only token counts.

## What Changes

- Label native request context figures as input estimates in the existing context usage event.
- Record explicit unknown cost alongside native provider-reported token totals when those totals carry no billing information.
- Keep the existing event, trace and aggregate usage fields available to current callers.

## Capabilities

### New Capabilities

- `native-request-usage-basis`: Distinguish estimated request context, measured native usage and unavailable billing in the Rust gateway.

### Modified Capabilities

## Impact

Affects native chat context usage events and usage summaries stored on the owner-scoped assistant trace. Individual source provenance and price calculation are separate requirements.
