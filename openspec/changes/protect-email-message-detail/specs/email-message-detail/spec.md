## ADDED Requirements

### Requirement: Private message detail responses
The gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD responses for /api/email/messages/:id and preserve account ownership.

#### Scenario: Owner reads a message
- **WHEN** the owner requests a message in the local mailbox
- **THEN** GET returns 200 with the expected subject and body and HEAD returns 200 without a body, both with the private policy

#### Scenario: Message access fails
- **WHEN** another user selects the account, the owner selects a missing account or authentication is absent
- **THEN** GET and HEAD retain the respective 400, 400 and 401 statuses with the private policy and no message content, and HEAD has no body
