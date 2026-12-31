## ADDED Requirements

### Requirement: Private calendar event reads

GET and HEAD /api/calendar/events SHALL send Cache-Control `private, no-store`. HEAD SHALL preserve the GET status and have an empty body.

#### Scenario: Owner requests one event
- **WHEN** a signed-in device owner requests one event in a range containing two
- **THEN** return 200 and include only the earlier event on GET

#### Scenario: Invalid time range
- **WHEN** the owner supplies equal start and end times
- **THEN** return 400 without event details

#### Scenario: Other or anonymous user
- **WHEN** a user without accounts or an anonymous client requests events
- **THEN** return 400 or 401 respectively without disclosing appointments
