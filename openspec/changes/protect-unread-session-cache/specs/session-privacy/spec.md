## ADDED Requirements

### Requirement: Prevent caching of unread counts

The Rust gateway SHALL return Cache-Control private, no-store for each successful GET /api/sessions/unread-count response.

#### Scenario: Another account checks the same URL
- **WHEN** an owner with unread activity and a different owner without activity request their counts
- **THEN** each receives only their own count with status 200 and storage forbidden

#### Scenario: The owner reads the chat
- **WHEN** the owner has viewed the latest activity
- **THEN** the count returns to zero and storage remains forbidden

#### Scenario: No authentication
- **WHEN** the request has no credentials
- **THEN** the gateway rejects it with status 401
