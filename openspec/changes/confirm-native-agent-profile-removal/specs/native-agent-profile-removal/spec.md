## ADDED Requirements

### Requirement: Confirm an authorized agent profile removal

The Rust gateway SHALL report a successful saved-agent profile removal only after verifying that the profile and its owner-scoped reporting and Thread links are absent and committing the transaction. An unconfirmed removal SHALL roll back and return a failure without disclosing private records or database diagnostics.

#### Scenario: The deleted profile remains present

- **WHEN** an authorized owner removes a profile and the store reports a deleted row while that profile remains present before commit
- **THEN** return a failure and roll back the owner-scoped link changes
- **AND** leave the profile available for an authorized retry

#### Scenario: A related link remains

- **WHEN** the profile deletion succeeds but one of the owner's reporting or Thread links still references it before commit
- **THEN** roll back the removal and the other link changes

#### Scenario: The owner successfully removes a profile

- **WHEN** the profile and the intended owner-scoped links have been removed
- **THEN** report success after commit and emit the existing owner profile update where the caller already publishes it
- **AND** preserve unrelated profiles and relationships

#### Scenario: The caller has no owned target

- **WHEN** a caller requests removal of an absent profile or a profile owned by another user
- **THEN** return the existing missing-profile result without changing any profile or relationship
