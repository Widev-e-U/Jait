## ADDED Requirements

### Requirement: Recheck membership for saved tool approvals
The gateway SHALL reject a request for saved approvals if the authenticated account no longer exists.

#### Scenario: An account reads its saved approval
- **WHEN** a registered user saves one approval and reads the list
- **THEN** the list contains the saved tool and carries Cache-Control private, no-store

#### Scenario: The account disappears between requests
- **WHEN** the same login requests the list after its user record is removed
- **THEN** the response matches the anonymous 401 login_required response with no approval data
