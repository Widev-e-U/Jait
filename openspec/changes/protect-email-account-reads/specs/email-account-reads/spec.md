## ADDED Requirements

### Requirement: Private email account reads
The account list SHALL serve GET and HEAD with Cache-Control `private, no-store`. HEAD SHALL return an empty body without invoking mailbox setup.

#### Scenario: An authenticated caller lists accounts
- **WHEN** an owner or a different user requests the list
- **THEN** GET returns only that user's accounts and HEAD returns 200 even with a JSON body containing invalid setup data

#### Scenario: Missing authentication
- **WHEN** an anonymous caller sends GET or HEAD
- **THEN** the gateway returns 401 with the same cache protection

#### Scenario: Invalid mailbox setup
- **WHEN** the owner posts an empty JSON object
- **THEN** the existing mailbox validation rejects it without contacting a server
