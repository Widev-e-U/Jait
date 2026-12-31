## ADDED Requirements

### Requirement: Private reminder lists

GET and HEAD /api/reminders SHALL send Cache-Control `private, no-store`. HEAD SHALL return the GET status without a body.

#### Scenario: Signed-in accounts
- **WHEN** two users read the list
- **THEN** return 200 and include only the caller's reminders in each GET response

#### Scenario: Anonymous request
- **WHEN** the request lacks authentication
- **THEN** return 401 without reminder content
