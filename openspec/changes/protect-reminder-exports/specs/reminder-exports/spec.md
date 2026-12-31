## ADDED Requirements

### Requirement: Private reminder exports

GET and HEAD /api/reminders/export.md SHALL send Cache-Control `private, no-store`. HEAD SHALL return the GET status without a body.

#### Scenario: Signed-in account
- **WHEN** a signed-in user requests the export
- **THEN** return 200 with the Markdown type and existing filename and include only that account's reminders on GET

#### Scenario: Anonymous request
- **WHEN** the request lacks authentication
- **THEN** return 401 without reminder content
