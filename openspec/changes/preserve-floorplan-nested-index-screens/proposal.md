## Why

Floorplan's source scanner removes the literal directory `index` from a Next Pages Router screen hint. Files such as `pages/index/settings.tsx` and `pages/settings.tsx` then share a URL, and the builder keeps only one of the screens.

## What changes

- Restore omitted screens when two ordinary source-backed Next Pages Router pages in the same mapped app collide because of a literal `index` directory.
- Keep the existing screen IDs for the ordinary URLs and preserve HTTP route IDs, graph file paths and the canonical scan and authored inputs.
