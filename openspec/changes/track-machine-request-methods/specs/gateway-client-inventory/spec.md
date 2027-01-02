## ADDED Requirements

### Requirement: Machine enrollment and listing are distinct contracts

The migration inventory SHALL record each reviewed machine request method and path separately and require binary evidence for each public mapping.

#### Scenario: An enrollment shares the listing path

- **WHEN** the typed client lists machines, saves a machine and requests an action
- **THEN** the inventory retains GET /api/machines, POST /api/machines and POST /api/machines/actions exactly once each
- **AND** a test for a different method alone cannot establish coverage

#### Scenario: A paused enrollment belongs to the gateway owner

- **WHEN** the owner saves a paused machine for an owned project in the isolated gateway
- **THEN** the owner can list and remove that entry using the current version
- **AND** another user cannot list, change or remove the entry
- **AND** an outdated version cannot remove a newer entry

#### Scenario: An unauthenticated caller tries to manage machines

- **WHEN** the caller requests a listing, enrollment or action
- **THEN** the gateway rejects the request before changing any saved entry
