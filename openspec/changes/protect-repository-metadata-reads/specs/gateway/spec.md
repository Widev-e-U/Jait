## ADDED Requirements

### Requirement: Private repository reads
The gateway SHALL forbid storage of GET and HEAD repository list and strategy responses and keep HEAD read-only.

#### Scenario: Repository metadata
- **WHEN** an owner sends HEAD to the list or strategy
- **THEN** return 200 with no body and Cache-Control no-store without creating repositories, assigning projects or updating strategy

#### Scenario: Authorized reads
- **WHEN** an owner reads the list or strategy with GET
- **THEN** preserve GET synchronization and response data and return Cache-Control no-store

#### Scenario: Access boundaries
- **WHEN** an anonymous reader requests either resource or another account requests a private strategy
- **THEN** preserve 401 or 404 respectively and forbid storage for GET and HEAD
