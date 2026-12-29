## Why

The bundled Floorplan route matcher omits explicit-method Fetch links to Express routes registered with `app.all`. The built graph can therefore omit a catalog request even though it lists the corresponding route.

## What changes

Recover a missing link in managed Linux builds and source-backed refreshes when the scanned source proves an exact literal match to a uniquely recorded Express `app.all` route.

## Impact

The managed build uses the existing private scan input. The standalone scanner, saved scan, route labels, and authored files retain their existing formats.
