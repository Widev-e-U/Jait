## Approach

Use the existing test-only Rust workspace provider. Mutate the first caller's
returned location and scope vectors, then read the second caller's location,
scope and integration result. Compare with the socket-isolated TypeScript fixture.
