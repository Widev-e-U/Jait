## ADDED Requirements

### Requirement: GitHub App registration state privacy

The Rust gateway SHALL instruct clients to avoid storing successful GitHub App setup responses.

#### Scenario: An owner starts registration

- **WHEN** an owner submits a valid app name
- **THEN** the response returns 200 with Cache-Control: no-store and nonempty state accepted by the mock registration callback

#### Scenario: Registration cannot begin

- **WHEN** setup is requested anonymously, by another owner, or with a blank name by the owner
- **THEN** the respective statuses are 401, 404 and 400 and no response contains registration state
