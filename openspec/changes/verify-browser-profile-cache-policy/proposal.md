## Why

Browser-profile responses contain private account state. Verify that the Rust gateway applies its cache policy when an authenticated request fails during body parsing.

## What Changes

- Add offline binary coverage for malformed and oversized browser-profile requests.
- Compare the response headers against the TypeScript route with Fastify's in-process injection.

## Capabilities

- Added `browser-profile-cache-policy` verification.
