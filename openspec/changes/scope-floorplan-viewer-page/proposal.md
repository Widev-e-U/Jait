## Why

The managed Floorplan viewer opens the built map through the gateway. The page read should stay inside the selected project even if the expected HTML has been replaced with a filesystem link.

## What Changes

Use the scoped project reader when serving the managed viewer. Keep the existing missing-map response when the built page cannot be opened within that scope.

## Impact

This covers the managed page-opening portion of the bundled Floorplan open command. The standalone server lifecycle remains with the bundled command.
