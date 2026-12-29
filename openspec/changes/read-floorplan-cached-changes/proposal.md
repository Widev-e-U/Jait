## Why

The bundled recent-work script aborts before reporting valid cached changes if one optional change list is missing.

## What Changes

Add a managed Floorplan query for the changes cached by the last map refresh. Report the valid lists when an older cache omits a list, and link changed paths to exact cards from the built graph.

## Impact

The managed query reads the authorized built graph and refresh cache. The standalone command continues to provide Git status, commit history, and highlight authoring.
