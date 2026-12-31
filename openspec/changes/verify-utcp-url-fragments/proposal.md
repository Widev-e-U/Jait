## Why

The remote manual tests do not exercise all six reference URL examples together. The TypeScript URL policy also accepts a fragment containing a synthetic access token.

## What Changes

Test the existing Rust descriptor validator with those six cases and a fragment. Keep registration disabled and leave the network and approval rules unchanged.
