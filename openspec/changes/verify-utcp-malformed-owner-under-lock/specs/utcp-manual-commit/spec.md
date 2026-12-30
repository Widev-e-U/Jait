## ADDED Requirements

### Requirement: Locked proposals reject invalid saved target ownership

The staged manual validator SHALL refuse a target with an absent, null, blank or numeric owner when it reads the configuration under the commit lock.

#### Scenario: Invalid owner appears after approval

- **WHEN** an owner approves creation or replacement once and the target acquires invalid ownership while the proposal waits
- **THEN** validation refuses the candidate, releases the lock and leaves all stored bytes unchanged

#### Scenario: The saved target remains unchanged

- **WHEN** the approved replacement still matches the owned target
- **THEN** validation returns a candidate holding the lock without writing any bytes
