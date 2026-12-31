## ADDED Requirements

### Requirement: Private calendar account lists

GET and HEAD /api/calendar/accounts SHALL send Cache-Control `private, no-store`. HEAD SHALL preserve the GET status and return an empty body.

#### Scenario: Signed-in users
- **WHEN** a device owner and a second user with no devices read their accounts
- **THEN** both receive 200 and only the owner's GET lists the device

#### Scenario: Anonymous request
- **WHEN** a client omits authentication
- **THEN** return 401 without account details
