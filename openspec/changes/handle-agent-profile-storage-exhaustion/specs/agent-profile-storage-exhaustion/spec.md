## ADDED Requirements

### Requirement: Report storage exhaustion when saving an agent profile

The Rust gateway SHALL report storage exhaustion when an authorized profile save fails because the gateway's database cannot complete the write within its available storage. The failure SHALL leave existing profiles and their relationships intact, and any cleanup of stored data SHALL require separate authorization.

#### Scenario: An authorized profile creation runs out of storage

- **WHEN** an authorized HTTP or mounted tool request to create a profile receives a storage-full result from the database
- **THEN** return HTTP 507 or an equivalent tool failure explaining that storage is full
- **AND** leave existing profiles and reporting relationships intact without creating a partial profile or publishing a successful save

#### Scenario: Capacity later becomes available

- **WHEN** capacity is restored and the owner explicitly retries saving the profile
- **THEN** apply the normal authorization and validation checks
- **AND** report success only after the save transaction commits

#### Scenario: A request lacks authority or encounters a different storage error

- **WHEN** an unauthenticated or foreign caller requests a profile change, or an authorized request fails for a reason other than storage exhaustion
- **THEN** return the existing authorization or generic failure response as applicable
- **AND** leave stored records and profile lifecycle state intact
