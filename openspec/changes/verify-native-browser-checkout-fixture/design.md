## Scope

Build an Axum checkout fixture inside the integration test. Serve it on a
random loopback port and register it through the composed application's
existing preview registry. Keep the upstream router in test code. Use a
client that follows no redirects and read each expected redirect explicitly.
The fixture models the two HTTP redirects, shipping form and form result.
It does not model the rest of the storefront or execute browser scripts.

Decode URL-encoded inputs using the first value per field, matching the
reference fixture's ordinary form behavior. Limit request bodies to 16 KiB.
Treat an all-whitespace name the same as a missing name. Report a 422 shipping
form for invalid input, and keep the 303 payment redirect for valid input.
