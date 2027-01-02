## Why

Folder picker responses can expose a device name, home directory or the contents of a private folder after the caller has signed out. Remote failures can include path details too.

## What Changes

Send a private, no-store cache policy from the three Rust filesystem browsing endpoints, including HEAD requests, unauthenticated responses and errors. Keep node selection, authorization and local directory filtering in place.

## Impact

The Rust folder picker and project file routers share a private read policy. Each has an independent binary regression. The reference gateway and the deployed service stay untouched.
