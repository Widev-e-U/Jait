## Why
A shared cache could retain an email authorization URL containing one-time state.
## What Changes
Prevent storage of email connection responses, including refusals.
## Impact
Only the Rust GET and HEAD connection route and its offline regression change. No provider requests or callback changes are required.
