## ADDED Requirements

### Requirement: Pull request header requests use read authority only

The gateway SHALL dispatch GET and HEAD to the repository owner's read service for the list, details and diff. All three reads SHALL prevent response storage. Only an explicit PATCH may request changes to a pull request's title, body or state.

#### Scenario: An owner asks for pull request headers

- **WHEN** an owner sends HEAD to the list, detail or diff after allowing the read
- **THEN** the gateway uses the same lookup as GET and returns the same status, a private, no-store policy and no body
- **AND** a detail request containing edit fields remains a read and issues no edit

#### Scenario: The caller lacks access

- **WHEN** an anonymous or different user requests these resources
- **THEN** login and ownership errors retain their status and prevent storage
- **AND** neither case calls the repository service for a remote operation

#### Scenario: The owner explicitly edits a pull request

- **WHEN** the owner uses PATCH
- **THEN** the existing write approval still applies independently of read permission
- **AND** a denial leaves the repository unchanged
