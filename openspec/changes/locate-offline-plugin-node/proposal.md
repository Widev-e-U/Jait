## Why

The isolated plugin lifecycle case clears the child environment. The gateway searches /bin and /usr/bin for Node, but the pinned offline image keeps its runtime in /usr/local/bin. Enabling the synthetic plugin fails before setup can run.

## What Changes

Expose the image's existing Node runtime through a read-only launcher for the single plugin lifecycle case. Preserve the existing test, gateway code and all offline restrictions.

## Impact

Only matrix fixture preparation and its tests change. There is no dependency installation or host command search change.
