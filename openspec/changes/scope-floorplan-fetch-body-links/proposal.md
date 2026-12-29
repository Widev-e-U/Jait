## Why

Floorplan can draw an HTTP link to a route when its path appears only in the body of a Fetch request. The map then shows a request the caller never made.

## What changes

In managed Rust Floorplan builds and source-backed refreshes, omit an inferred link when verified JavaScript or TypeScript source shows that the path is a direct string body option of a supported Fetch call.

## Impact

Keep genuine links, documented endpoints, authored files, and the saved scan. Preserve links when the source has changed or another request could account for the same link.
