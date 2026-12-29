## Why

The bundled Serverless extractor can show an HTTP route whose named handler is private to its source module. That route and its inferred links make it look like the service can invoke the private function by name.

## What changes

In managed Floorplan builds, check exact source provenance for directly attributed Serverless routes. Suppress a route only when a supported module proves the handler name belongs to an unexported local declaration.

## Impact

Keep valid exports, unresolved files, wrapped targets, re-exports, dynamic module formats and independent graph links on their existing paths.
