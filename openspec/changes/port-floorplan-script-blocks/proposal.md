## Why

The Rust Floorplan exporter builds its Content Security Policy from script tags. The current text search also counts script-like text in HTML comments and text-only elements.

## What Changes

Use the gateway's existing HTML tokenizer to identify script elements and collect the inline script text that contributes to the export policy.

## Impact

The exported page receives hashes for its inline scripts and keeps the existing offline policy.
