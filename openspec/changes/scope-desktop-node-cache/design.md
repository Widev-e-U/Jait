## Decisions

Use the desktop state path already accepted by the private desktop entrypoint. Open it through the existing scoped directory API. Require ownership by the gateway user and owner-only state access before opening or creating the cache. Use the existing no-symlink directory operations for the cache beneath the state root.

Keep the opened cache directory alive in the Floorplan service and give Node its descriptor-backed path. Preserve the existing inherited value when the operator sets a nonempty Node cache location. When the cache is disabled or the scoped directory is unavailable, use the existing child launch configuration.

Verify the known Node bootstrap and the managed gateway with disposable state directories. Check the directory Node actually used, including the exact name with trailing whitespace.
