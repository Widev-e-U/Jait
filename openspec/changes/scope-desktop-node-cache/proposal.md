## Why

The JavaScript launcher derives its default Node compile cache by trimming the desktop state directory argument. A valid Linux directory name ending in a space can send cache files to a differently named sibling.

## What changes

Give Floorplan Node children launched by the Linux desktop gateway a default compile cache scoped to the exact authorized desktop state directory. A configured cache location and the Node cache-disable setting keep their existing precedence.

## Impact

The desktop bridge applies the default to its managed Floorplan processes. The launcher continues when a safe cache directory is unavailable.
