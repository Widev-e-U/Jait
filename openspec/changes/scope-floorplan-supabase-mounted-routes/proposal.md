## Why

The bundled Floorplan scanner prefixes routes whose path matches a Supabase Edge Function's mount. It also retains bare routes declared in that function's entry file even when their paths are outside the function's mount. The built graph presents those declarations as endpoints and attaches inferred requests to them.

## What Changes

- Scope the managed Linux builder's Supabase route projection when the same entry file has a verified mounted route.
- Omit out-of-mount declarations and their matching inferred HTTP links together.
- Preserve direct function routes, routes from other files, and publication through the existing authorized builder.

## Impact

- Affected specs: `floorplan-build`
- Affected code: Rust Floorplan build input preparation and the existing binary Floorplan fixture
