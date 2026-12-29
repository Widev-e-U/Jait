## ADDED Requirements

### Requirement: Agent subscription body errors prohibit storage

The native agent subscription endpoint SHALL send `Cache-Control: no-store` on authenticated requests it rejects because the body is unreadable, exceeds the configured limit, or is invalid JSON.

#### Scenario: An authenticated subscription request contains a malformed or oversized body

- **WHEN** an authenticated caller submits malformed JSON or exceeds the subscription body limit
- **THEN** the gateway rejects the request using the existing body error response
- **AND** the response prohibits storage and no subscription is written
