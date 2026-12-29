## Why

Authenticated agent subscription requests bypass the route's no-store response policy when the body cannot be read or decoded.

## What Changes

Apply the existing response cache policy to authenticated subscription body errors and verify it through the gateway binary.

## Impact

The subscription handler and its offline fixture change. Authentication, body limits, error codes, persistence, and webhook handling retain their existing behavior.
