## ADDED Requirements

### Requirement: Private email folder responses
The gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD responses for /api/email/folders and preserve account ownership checks.

#### Scenario: Owner lists folders
- **WHEN** the owner requests the local mailbox folders
- **THEN** GET returns 200 with INBOX and Trash and HEAD returns 200 without a body, both with the private policy

#### Scenario: Folder access fails
- **WHEN** another user selects the account, the owner selects a missing account or authentication is absent
- **THEN** GET and HEAD retain the respective 400, 400 and 401 statuses with the private policy and no folder list, and HEAD has no body
