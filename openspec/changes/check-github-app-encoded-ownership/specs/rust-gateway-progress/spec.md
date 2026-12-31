## ADDED Requirements

### Requirement: Encoded GitHub App ownership

The Rust gateway SHALL decode the agent path segment once and apply the same ownership and cache protections to equivalent GitHub App identifiers.

#### Scenario: Owner reads the encoded agent

- **WHEN** the owner requests connection detail with the first letter percent encoded
- **THEN** the response matches the plain identifier and carries Cache-Control: no-store

#### Scenario: Another owner requests encoded detail or intake

- **WHEN** another authenticated user requests either resource through the encoded identifier
- **THEN** each response returns 404 with only the agent_not_found detail and Cache-Control: no-store

#### Scenario: A second decoding would select an existing agent

- **WHEN** the owner requests detail with the percent sign encoded again and no agent matches the once-decoded identifier
- **THEN** the response returns 404 with only the agent_not_found detail and Cache-Control: no-store
