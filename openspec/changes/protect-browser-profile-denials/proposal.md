## Why
A signed-out browser can receive a profile lookup denial without an explicit cache policy.

## What Changes
Apply the existing no-store policy to authentication failures on profile reads.

## Impact
Only the Rust browser profile GET handler and its binary regression change.
