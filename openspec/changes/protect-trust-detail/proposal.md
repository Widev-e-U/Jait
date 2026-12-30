## Why
A cached trust detail can preserve approval counts after a reset.

## What Changes
Prevent storage of successful individual trust reads just as the gateway does for trust lists.

## Impact
Keep the shared trust model, authentication, reset behavior and response bodies intact. No deployment or database changes are needed.
