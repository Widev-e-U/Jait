## ADDED Requirements

### Requirement: Private mobile session lists
The Rust gateway SHALL send `Cache-Control: private, no-store` on GET and HEAD for /api/mobile/os-tool/sessions while preserving existing session visibility.

#### Scenario: Two signed-in owners
- **WHEN** each owner requests the list while one session is archived
- **THEN** GET returns only that owner's active sessions and HEAD returns no body
- **AND** both methods return 200 with the private no-store policy

#### Scenario: Anonymous request
- **WHEN** an anonymous client requests the list
- **THEN** both methods return 401 with the same cache policy and HEAD returns no body
