## Decisions

Use the existing response policy for private reads. Keep the route matcher responsible for dropping HEAD response bodies. Match HEAD explicitly with GET in each read branch. Keep action methods unchanged.

## Verification

Record the retired handlers' behavior using a signed fixture, Fastify injection and an in-memory connector without external networking. Exercise the composed Rust gateway in an isolated offline container with the existing Telegram loopback fixture. Compare list, status, setup and missing-channel responses with and without a login. Check HEAD bodies, cache policy, token redaction and a stable pairing link. Retain the original lifecycle, restart, setup and denial cases.
