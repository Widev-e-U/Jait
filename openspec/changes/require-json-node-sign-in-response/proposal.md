## Why

Node sign-in can use a token from a response that the gateway did not identify as JSON. The login endpoint already emits JSON for a successful login.

## What changes

Require a single JSON content type before reading a successful sign-in response. Keep the existing response size limit, token validation and fixed diagnostics.
