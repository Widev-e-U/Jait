## ADDED Requirements

### Requirement: Private folder picker replies

The gateway SHALL prevent storage of device lists, home paths, directory listings and their errors without changing node permissions or filesystem results.

#### Scenario: An authenticated user browses locally

- **WHEN** a caller lists nodes, queries gateway roots or browses a directory
- **THEN** each success has one private, no-store policy and preserves the existing node, home and filtered listing data

#### Scenario: Browsing fails

- **WHEN** a path is missing, a file is selected as a directory or a remote node is unavailable
- **THEN** the original error status and code carry the private cache policy and no local listing is substituted

#### Scenario: A user is signed out

- **WHEN** an anonymous client requests any of these three paths
- **THEN** authentication still fails and the response cannot be cached

#### Scenario: A client requests the headers

- **WHEN** a client sends HEAD
- **THEN** the reply retains the corresponding status and cache policy without a body
