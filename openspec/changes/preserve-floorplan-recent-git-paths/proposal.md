## Why

The bundled Floorplan recent-work script parses Git's display text as file paths. It misidentifies paths containing quotes, non-ASCII characters, or a literal arrow, and can link a rename to the wrong card.

## What changes

Add a read-only recent-work query for the checkout at the authorized project root. Resolve uncommitted paths and rename destinations exactly before matching them to cards on the built map.

## Impact

The managed Rust Floorplan query gains a recent-work command. The first slice covers uncommitted changes in the root checkout. Commit history, nested repositories, and authoring highlights remain outside this slice.
