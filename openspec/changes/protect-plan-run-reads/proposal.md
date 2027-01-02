## Why

The gateway serves run history, approval state, task reports and review branches to an authenticated reader. These GET and HEAD replies currently carry no explicit restriction on storage. Even a denial can reveal whether a reader has access.

## What Changes

Apply the existing private read policy to the plan-run router, including the signed-in template list and access errors. Keep the existing routes, ownership checks, request handling and data intact. Link the isolated privacy test alongside the original binary tests.

## Impact

Only the Rust plan-run router, its binary coverage and migration evidence change. The retired gateway is a read-only reference. This change grants no approvals and starts no work. The new integration fixture needs the existing verified Git executable for its own local checkout.
