## ADDED Requirements
### Requirement: Detect stale graphs
The gateway SHALL distinguish freshness from build success and guide agents toward source verification.
#### Scenario: Checkout moved
- **WHEN** a ready graph has a different revision
- **THEN** status reports stale and a read does not start a build
### Requirement: Refresh on request
The panel SHALL support automatic refresh only when enabled for the open project.
#### Scenario: Refresh enabled
- **WHEN** a check detects a stale ready graph
- **THEN** request one rebuild and stop automatic retries on failure
### Requirement: Report graph activity
The gateway SHALL count successful graph tool queries and paths and distinct sessions within each owner and project.
#### Scenario: Repeated lookup
- **WHEN** a session makes two successful queries
- **THEN** status shows two queries and one session
