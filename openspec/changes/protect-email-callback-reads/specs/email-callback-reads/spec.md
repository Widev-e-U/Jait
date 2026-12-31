## ADDED Requirements

### Requirement: Private email authorization pages
The Rust gateway SHALL send `Cache-Control: private, no-store` on email OAuth callback HTML and preserve existing origin checks, escaping and single-use state handling.

#### Scenario: Authorization fails
- **WHEN** an email callback reports denial or lacks a code
- **THEN** GET returns protected HTML and HEAD returns the same cache policy with no body

#### Scenario: Teams shares the callback
- **WHEN** a Teams calendar callback reports denial
- **THEN** the gateway retains its plain text response and exact `no-store` policy
