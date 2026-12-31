## Why
A local deployment waited 21 minutes before preparing assets and queued again after preparation. Concurrent requests also repeat builds.

## What Changes
Prepare assets immediately, alternate deployments with background work under contention, share matching runner requests, isolate more native tests and report live queue state.

## Impact
Local Linux deployment and gateway runner tooling. Existing compiler memory limits remain in force.
