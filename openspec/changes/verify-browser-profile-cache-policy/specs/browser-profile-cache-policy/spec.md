## ADDED Requirements

### Requirement: Browser profile body rejection cache policy

The Rust gateway SHALL mark authenticated browser-profile POST body errors with `Cache-Control: no-store` and preserve profiles on body rejection.

#### Scenario: An authenticated body cannot be processed

- **WHEN** an authenticated browser-profile POST contains malformed JSON or exceeds the body limit
- **THEN** the gateway rejects it with the existing HTTP 400 response and `Cache-Control: no-store`
- **AND** the owner's saved profiles are unchanged
