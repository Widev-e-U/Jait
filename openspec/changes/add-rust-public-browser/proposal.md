## Why

An approved HTTP(S) URL cannot open in a Rust chat unless it belongs to a local project preview. Owners need a live browser for public pages, scripts and interactions.

## What Changes

Route approved public navigation into a dedicated, temporary, isolated browser. Preserve local previews, including IPv6 loopback addresses in the local container helper, and the existing per-action review flow. Use Obscura for public browsing by default. Keep the existing local Chromium preview and allow administrators to explicitly select Chromium for public sessions. Adapt engine control and live display to the current gateway protocols, and reuse the live session for subsequent actions.

## Capabilities

### New Capabilities
- `public-browser` covers approved external navigation, isolation and live controls.

## Impact

Rust gateway browser tools, Docker launcher, network relay, preview lifecycle, chat browser panel and the tool list in Settings. Keep existing clients compatible by adding an optional public session marker. Keep browser actions from chained tools visible in chat, including a safe failure result for interrupted steps. Match the available controls to the active session and keep public addresses out of browser recovery storage. No storage migration or automatic activation.
