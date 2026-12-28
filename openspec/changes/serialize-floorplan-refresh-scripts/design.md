## Context

The Floorplan service shares a result between overlapping requests for the same project and script. It uses separate entries for scans and builds, which can run at the same time and access the same scan cache.

## Decision

Acquire a project mutex inside the initializer for the shared script result. Keep the guard for the life of that script invocation. Using the initializer lets duplicate requests await the same result and leaves the existing cancellation path in control of the child. Key the mutex by the same normalized project path as the service. Remove expired mutex entries when introducing a new key.

Refresh continues to call scan, then build. The mutex covers individual gateway subprocesses. Manual invocation of the bundled scripts does not share this mutex.
