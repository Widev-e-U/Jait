## ADDED Requirements

### Requirement: Explicit agent profile actions
The Rust agent.profiles handler SHALL accept only list, get, create, update and delete and reject all other actions before calling the storage port.

#### Scenario: Unsupported action with a valid update payload
- **WHEN** an authenticated caller omits the action or supplies an unknown or non-string action with an existing ID and valid changes
- **THEN** the handler returns failure without reading or writing a profile, checking providers or allocating an ID

#### Scenario: Existing restrictions
- **WHEN** an unauthenticated management call or a disallowed inspection call supplies an invalid action
- **THEN** the handler preserves its authentication or inspection error respectively

#### Scenario: Supported operations
- **WHEN** the owner supplies valid inputs for each documented operation
- **THEN** each operation still uses the owner-scoped port and only create allocates a new ID
