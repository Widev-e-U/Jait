## ADDED Requirements
### Requirement: Private stored runtime snapshots
The Rust gateway SHALL prevent caching of successful stored runtime reads and retain owner authorization.
#### Scenario: Owner polls runtime
- **WHEN** an owner reads runtime with a held or ready queued message
- **THEN** the gateway returns the existing idle or queued snapshot with status 200 and Cache-Control: private, no-store
#### Scenario: Another account polls runtime
- **WHEN** a different account requests the stored runtime
- **THEN** the gateway returns 404
