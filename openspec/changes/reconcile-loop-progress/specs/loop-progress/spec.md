## ADDED Requirements
### Requirement: Initial progress reconciliation
The gateway SHALL reconcile progress after subscribing to a ledger.
#### Scenario: An immediate write
- **WHEN** a ledger becomes malformed immediately after observation
- **THEN** the loop marks progress stale and recovers on valid data without advancing its revision
