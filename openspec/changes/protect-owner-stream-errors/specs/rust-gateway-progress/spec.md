## ADDED Requirements

### Requirement: Prevent reuse of owner stream errors

The Rust owner snapshot stream SHALL return Cache-Control no-store for client and server errors and preserve successful stream headers.

#### Scenario: An unauthorized caller requests a snapshot
- **WHEN** an anonymous caller requests a session or another account requests a foreign or missing session
- **THEN** the response forbids storage and retains the original 401 or 404 status without exposing the snapshot

#### Scenario: The owner reconnects
- **WHEN** the owner requests the same idle session
- **THEN** the successful event stream retains no-cache, no-transform and returns its snapshot and done frame
