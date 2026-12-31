## Why

Dismissed Floor Plan findings contain saved project data. The TypeScript reference leaves the cache policy unspecified when serving this data.

## What Changes

- Prevent caching of dismissed-finding reads and their error responses.
- Preserve authentication, project selection, and response bodies.

## Impact

GET and HEAD on `/api/floorplan/api/health/dismissed` gain a cache directive.
