## Why

The bundled worksheet generator writes worksheet files and description skeletons when it lists files that need descriptions. The managed Floorplan query can provide the worksheet counts directly from the built graph so the user can review the scope before running the generator.

## What Changes

Add a read-only managed query that lists worksheet groups, counts and audiences for description work. Use the existing authorized project and built graph. Retain the standalone generator for source excerpts, text worksheets and description skeletons.

## Impact

The managed query adds a worksheet preview. Existing worksheet files and descriptions retain their contents.
