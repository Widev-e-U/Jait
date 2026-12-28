## Why

Editors including Windows PowerShell can add a UTF-8 byte order mark to JSON.
Floorplan's bundled reader supports this convention. The gateway status route
currently treats marked JSON artifacts as missing.

## What Changes

- Recognize a single leading UTF-8 marker when the authenticated Rust status
  route reads the scan, architecture, and graph.
- Keep the existing scoped descriptor reads, strict JSON parsing, and
  timestamp and metadata fallbacks.
