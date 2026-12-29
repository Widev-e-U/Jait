## ADDED Requirements

### Requirement: Preserve source boundaries on native chat memory saves

The gateway SHALL constrain replacement candidates to the executing chat's own agent source and scope. Content similarity SHALL NOT authorize transferring another source's identifier, evidence or expiration.

#### Scenario: An owner saves a shared decision in a private chat

- **WHEN** the owner saves matching project content in a different private chat and later adds private details
- **THEN** retain the original shared ID, content, expiration and source
- **AND** allow a project member to find only the shared entry with no private detail or source identifier
- **AND** preserve the private ID and creation time on correction

#### Scenario: A shared chat repeats a private fact

- **WHEN** an authorized save in a shared chat matches a separate private record or a compaction record
- **THEN** attribute the new entry to the actual executing chat and leave the prior evidence intact
- **AND** do not include prior private source identifiers in the shared result

### Requirement: Present identical owner preferences once in chat search

The gateway SHALL collapse identical authorized contact content with matching expiration before ranking and limiting native chat search. It SHALL preserve independent source rows and the existing result structure.

#### Scenario: Two chats save the same preference

- **WHEN** the same owner saves identical preferences with the same expiration in two chats
- **THEN** preserve both records and return one matching preference using the latest update with a stable tie break
- **AND** a repeated preference cannot consume the place of another equally relevant result

#### Scenario: Two sources have different restrictions

- **WHEN** matching records differ in expiration, project audience or owner
- **THEN** keep different expirations and project records distinct and exclude unauthorized records before grouping
- **AND** preserve case-sensitive differences and unrelated content

#### Scenario: The representative is forgotten

- **WHEN** the owner deletes just the returned entry by ID
- **THEN** remove only that entry and return the other authorized source on the next search
- **AND** do not report complete erasure of the preference
