## Why

When a source file calls Bun.serve, the bundled Floorplan extractor can report routes from unrelated objects in that file. The resulting map can show preview or nested configuration paths as served endpoints.

## What changes

For the supported literal Bun.serve form, use the project source to verify which table belongs to the actual inline server configuration. Suppress only uniquely identified declarations from unrelated objects in the private scan used for managed build and refresh.

## Impact

Keep the canonical scan and authored source intact. Retain normal behavior when the source or route association is ambiguous.
