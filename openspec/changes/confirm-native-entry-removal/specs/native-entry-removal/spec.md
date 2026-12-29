## ADDED Requirements

### Requirement: Check that the selected native entry is gone

The gateway SHALL acknowledge an authorized native single-entry deletion only after one direct deletion, absence of the requested ID in the selected table and successful commit. It SHALL preserve the existing authorization checks, miss semantics and callback boundaries.

#### Scenario: An ordinary reminder reappears

- **WHEN** a matched reminder deletion changes one row and a trigger restores its ID
- **THEN** return the generic database failure, roll back and leave the original record and unrelated rows intact
- **AND** never invoke the memory port for that request

#### Scenario: A memory reappears under changed provenance

- **WHEN** the registry or native reminder memory port deletes a permitted entry and the same ID returns with altered content or ownership
- **THEN** report failure without exposing private data, roll back the mutation and preserve the original record
- **AND** do not delete the replacement or any other entry in a second attempt

#### Scenario: Storage fails during a chat deletion

- **WHEN** a write or verification fails after the chat request passes authorization
- **THEN** return a generic failure with no memory data or database diagnostics and do not commit a partial deletion

#### Scenario: A denied target or miss

- **WHEN** no authorized entry matches the supplied ID
- **THEN** preserve the corresponding missing result without exposing the existence of a foreign record or changing it

#### Scenario: A retry after recovery

- **WHEN** an authorized caller retries after the storage failure is removed
- **THEN** remove only the selected entry and return success after commit
- **AND** keep ordinary reminder precedence when IDs collide, with the usual missing response after both entries are removed
