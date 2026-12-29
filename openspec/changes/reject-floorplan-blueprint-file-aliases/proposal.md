## Why

The bundled Floorplan plan converter accepts some spellings of the same relative file as separate entries. Refreshing a saved blueprint can then create multiple map entries for one planned file.

## What changes

- Reject duplicate file identities before the Rust gateway replaces the blueprint scan cache.
- Keep the original converted path for each file in a valid plan.
