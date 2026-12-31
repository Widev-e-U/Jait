## ADDED Requirements

### Requirement: Private calendar lists

GET and HEAD /api/calendar/calendars SHALL return Cache-Control `private, no-store`. HEAD SHALL preserve the GET status with an empty body.

#### Scenario: Owner reads the list
- **WHEN** the owner lists calendars after device sync
- **THEN** return 200 and include the synced calendar on GET

#### Scenario: Other user requests a calendar list
- **WHEN** another user has no accounts or specifies the owner's account
- **THEN** return 400 without exposing the calendar

#### Scenario: Anonymous request
- **WHEN** authentication is missing
- **THEN** return 401 without exposing the calendar
