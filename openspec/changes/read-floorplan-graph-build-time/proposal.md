## Why

The Floorplan status panel can show when the generated HTML was copied as the map build time. Current graphs store their build time under `meta.generatedAt`.

## What Changes

- Read the graph's recorded build time in native Floorplan status.
- Keep the existing timestamp precedence for legacy graphs and the HTML modification time fallback.

## Impact

- Affected code is the Rust Floorplan status service and its isolated binary fixture.
- The authenticated GET /api/floorplan response keeps its current shape and scoped file reads.
