## Why

The GitHub App binary test invokes an openssl command absent from the offline image. This prevents its simulated installation and webhook checks from starting.

## What Changes

Use the existing image's Node crypto library for an ephemeral test identity as in the Teams fixture. Preserve the existing key type and size. Keep all GitHub requests local to the test and leave the production implementation alone.

## Impact

Only the integration fixture changes. Do not copy private keys into the repository or add executable mounts.
