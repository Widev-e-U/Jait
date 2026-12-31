## ADDED Requirements

### Requirement: Preserve saved vault mappings during plain replacement

The staged validator SHALL require an empty vaultVariables object on a matching saved target before requesting consent and again under the commit lock.

#### Scenario: Existing mapping or unknown mapping shape
- **WHEN** a matching target has a populated, missing or malformed mapping
- **THEN** staging leaves the file unchanged and creates no consent request

#### Scenario: Mapping added after approval
- **WHEN** the approved target gains a mapping while waiting for the lock
- **THEN** validation rejects the candidate, preserves the current bytes and releases the lock

#### Scenario: Unrelated mapping
- **WHEN** only another manual has a mapping and the approved target remains plain
- **THEN** the staged candidate passes validation without writing
