## ADDED Requirements

### Requirement: Private calendar configuration reads
GET and HEAD /api/calendar/config SHALL send Cache-Control `private, no-store`. HEAD SHALL preserve the GET status and have an empty body.

#### Scenario: Configured and unconfigured accounts
- **WHEN** the owner has configured Google and another account has not
- **THEN** each receives 200 and GET returns the respective provider flag and callback URI without the client secret

#### Scenario: Anonymous request
- **WHEN** the caller lacks authentication
- **THEN** return 401 without provider or callback details
