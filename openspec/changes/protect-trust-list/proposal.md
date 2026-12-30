## Why
A cached trust list can reveal security decisions or show outdated approval counts after a reset.

## What Changes
Prevent storage of successful authenticated trust lists. Preserve the shared trust model, authentication, response shape and existing action and reset routes.

## Impact
Only the Rust list response and isolated binary regression change. No database or deployment changes are needed.
