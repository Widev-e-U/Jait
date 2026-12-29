## Why

The public answer route has owner-only Rust gateway coverage. It needs a direct offline comparison for pending questions without a stored owner.

## What Changes

Verify the response, waiting result, resolution event and pending state when an authenticated caller answers an unowned question in the two implementations.
