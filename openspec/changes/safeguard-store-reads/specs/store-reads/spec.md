## ADDED Requirements

### Requirement: Store catalog reads stay private and read-only

The Rust gateway SHALL prevent storage of store search, detail and package replies on GET and HEAD and preserve authentication and the original read behavior without installing or removing skills.

#### Scenario: An authenticated client requests store headers

- **WHEN** a signed-in client requests a skill's headers with or without a JSON body
- **THEN** the gateway returns the GET status and a private, no-store policy with no response body
- **AND** the request only reads the skill and local installation state

#### Scenario: A client reads the catalog

- **WHEN** the client searches for a skill, reads its details or lists packages
- **THEN** GET retains the result fields and HEAD returns the same status with no body
- **AND** neither response can be stored, including when a skill lookup fails

#### Scenario: A signed-out client requests catalog data

- **WHEN** a client without credentials requests any of the three reads
- **THEN** the gateway preserves the authentication error and prevents storage
- **AND** no request reaches the registry

#### Scenario: Reading the catalog leaves installed skills unchanged

- **WHEN** all signed-in and anonymous reads complete
- **THEN** the fake registry has received only the expected lookups and no download
- **AND** the original skill files are unchanged
