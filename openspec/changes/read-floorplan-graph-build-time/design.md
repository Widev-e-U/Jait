## Context

The bundled builder writes `meta.generatedAt`, and the bundled status script reports that field. The TypeScript gateway reads the legacy top-level timestamp and then falls back to the HTML modification time.

## Goals

- Report the build time stored by the current graph builder after the HTML is copied or touched.
- Preserve the status response's string or null timestamp and its existing map availability checks.

## Decisions

Choose the first string timestamp from top-level `generatedAt` and nested `meta.generatedAt`, then use the existing scoped HTML metadata as the fallback. The status route continues to authenticate the request and opens both files through the project root.
