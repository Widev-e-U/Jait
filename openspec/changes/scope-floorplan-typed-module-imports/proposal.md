## Why

The bundled Floorplan resolver can link an explicit .mjs or .cjs import to an unrelated .ts file when TypeScript would select the same-named .mts or .cts source.

## What changes

Use the matching typed source for a uniquely attributed sibling import in managed Linux builds and source-backed refreshes. Require the exact scanned importer and both possible target files.

## Impact

Preserve canonical scan data, authored files, explicit runtime files, and the standalone CLI. The gateway applies the correction only when all scoped evidence agrees.
