## Why

The bundled Floorplan builder can fall back to Claude when a configured Codex or no-agent value contains surrounding whitespace. In the offline comparison, both padded selections fell back to Claude and rewrote two legacy Claude notes each.

## What changes

- Normalize surrounding whitespace and case for the recognized Floorplan agent selections in Rust gateway builds and refreshes.
- Use the existing fallback for missing or unrecognized values. Keep unattended and blueprint note protection and the project's Claude note opt-out.
