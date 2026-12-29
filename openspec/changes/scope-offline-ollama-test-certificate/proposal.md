## Why

The Linux credential test points its private gateway at a test certificate authority file. The file is absent in the read-only container, preventing the loopback proxy from demonstrating certificate validation.

## What Changes

Mount a verified read-only copy of the test certificate for this one case. Keep the existing trust and proxy settings inside the test.

## Impact

Only the offline runner and its tests change. No global trust settings change. The server identity stays out of runtime mounts.
