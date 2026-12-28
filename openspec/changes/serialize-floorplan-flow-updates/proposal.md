## Why

Concurrent requests to save or delete Floorplan flows can read the same list and overwrite each other's updates.

## What Changes

Serialize saved-flow updates for the same resolved project in the native gateway.

## Impact

The viewer still submits the same requests and receives the stored list. Concurrent updates to different flows in the same project both persist.
