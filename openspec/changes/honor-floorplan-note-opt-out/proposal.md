## Why

The bundled Floorplan builder can edit two legacy Claude note files before checking the opt-out marker in `CLAUDE.local.md`. A project that opted out can still have those notes rewritten during map generation.

## What changes

- Honor the marker before enabling legacy note migration in Rust gateway builds and source-backed refreshes.
- Continue building the graph and page and keep the existing opt-out report.
- Keep the existing behavior for projects that use the note and for blueprint, unattended, and Codex builds.
