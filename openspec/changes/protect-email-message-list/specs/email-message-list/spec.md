## ADDED Requirements

### Requirement: Private message list responses
The gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD responses for /api/email/messages while preserving account ownership and inbox cache semantics.

#### Scenario: Owner reads a cold inbox cache
- **WHEN** the owner requests the cached list for a saved account without a cached page
- **THEN** GET returns 200 with a null messages field and HEAD returns 200 without a body, both with the private policy

#### Scenario: Access fails
- **WHEN** another user selects the account, the owner selects a missing account or a request lacks authentication
- **THEN** GET and HEAD retain the respective 400, 400 and 401 responses with the private policy and no message list, and HEAD has no body
