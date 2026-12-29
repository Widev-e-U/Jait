## ADDED Requirements

### Requirement: Paired usage reflects exactly the owner's accounts

The fixture SHALL verify the complete set of account IDs, device identity and owner-specific node name.

#### Scenario: An owner revokes a node with two local account records

- **WHEN** each user has added another private account and the node credential is revoked
- **THEN** each summary SHALL contain exactly that caller's two accounts, with no foreign account or stale device name
- **AND** the initial single-account behavior SHALL remain covered

### Requirement: Removing a private session leaves no backend profile

The provider fixture SHALL verify that only the correct caller's backend remains after another user removes a session.

#### Scenario: Both users previously stored cookies

- **WHEN** one user clears a saved cookie
- **THEN** the other user SHALL still see exactly their own Ollama profile
- **AND** after that user clears the cookie, their forced summary SHALL be empty

### Requirement: An empty secret submission does not disclose prompt ownership

The fixtures SHALL distinguish missing or inaccessible requests from visible requests with invalid answers.

#### Scenario: Empty submission

- **WHEN** the request is missing or belongs to another user
- **THEN** the gateway SHALL return the same not-found error
- **AND** an empty submission by the owner of a pending request SHALL return HTTP 400 without resolving it
