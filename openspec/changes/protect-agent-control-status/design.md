## Approach

Apply a response middleware to the status GET route, including implicit HEAD. Set Cache-Control to private, no-store after the handler returns so early errors receive the same policy. Keep authentication, owner lookup and both write routes untouched.

## Verification

Use the existing two-owner binary scenario through halt and resume. Compare headers to the isolated TypeScript handler with synthetic state. Limit credit to cache policy.
