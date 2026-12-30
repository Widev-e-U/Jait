## ADDED Requirements

### Requirement: Protect draft review by account owner
The gateway SHALL authenticate draft requests and hide accounts belonging to another user.

#### Scenario: Anonymous draft review
- **WHEN** an anonymous caller posts a draft review request
- **THEN** the gateway returns 401 without mailbox data

#### Scenario: Another user reviews an owned draft
- **WHEN** a signed-in user requests review on a foreign account or a nonexistent account
- **THEN** both responses return 404 with the same account-not-found error

#### Scenario: Incomplete owner request
- **WHEN** the owner omits the draft id
- **THEN** the gateway returns 400 for the missing field before provider access
