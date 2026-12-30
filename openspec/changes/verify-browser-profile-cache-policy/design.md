## Design

Extend the authenticated browser-profile binary fixture to send malformed JSON and a body above both gateways' limits. Assert HTTP 400, the established Rust error body and `Cache-Control: no-store`. Read the profile list immediately afterward to check for state changes. Inject the same requests through Fastify with isolated auth, storage and browser dependencies to compare parser error headers.
