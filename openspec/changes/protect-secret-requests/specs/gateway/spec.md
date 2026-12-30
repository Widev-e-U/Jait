## ADDED Requirements

### Requirement: Prevent storage of pending secret prompts
The gateway SHALL send Cache-Control private, no-store on successful GET /api/secrets/requests responses without exposing another account's requests.

#### Scenario: An owner checks a terminal prompt
- **WHEN** the owner lists pending requests for the session during a password prompt
- **THEN** the matching request is present and the response forbids storage

#### Scenario: A different account checks all prompts
- **WHEN** another account without pending prompts checks the list
- **THEN** the list is empty and the response forbids storage
