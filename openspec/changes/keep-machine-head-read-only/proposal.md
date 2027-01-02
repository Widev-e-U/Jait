## Why

Axum sends HEAD requests to the GET handler by default. The shared machine handler only recognizes GET as a read, so a request for headers can reach the code that saves an enrollment.

## What Changes

Route machine reads separately from enrollment and action requests. Exercise the authenticated and signed-out paths using a paused machine in the isolated gateway.

## Impact

Keep the existing client methods, owner checks, version checks, cache policy and action permissions. No machine connection or live enrollment is needed.
