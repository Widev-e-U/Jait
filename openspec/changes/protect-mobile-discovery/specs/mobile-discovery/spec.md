## ADDED Requirements

### Requirement: Fresh mobile discovery
The Rust gateway SHALL return `Cache-Control: private, no-store` on GET and HEAD for /api/mobile/discovery while preserving origin restrictions.

#### Scenario: Public discovery
- **WHEN** a client requests discovery without an Origin header
- **THEN** GET returns 200 with the gateway name, discovery timestamp and HTTP and WebSocket addresses
- **AND** HEAD returns 200 without a body and both responses prohibit storage

#### Scenario: Disallowed origin
- **WHEN** an untrusted origin requests discovery
- **THEN** GET returns 403 with ORIGIN_FORBIDDEN
- **AND** HEAD returns 403 without a body and both responses prohibit storage
