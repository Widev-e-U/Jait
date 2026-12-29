## ADDED Requirements

### Requirement: Recheck native conversation tool callers at read time

The Rust gateway SHALL check the authenticated executing chat and its local or paired authority in the same database snapshot used for native session searches and chat traces. It SHALL retain the existing target permissions, project preference and same-chat restrictions. It SHALL reject an invalid caller before collecting or returning history.

#### Scenario: An active caller retrieves authorized evidence

- **WHEN** an active authorized chat searches the owner's prior conversations or requests a retained attempt by chat, message and call ID
- **THEN** preserve current-project preference for an unfiltered search and existing filters for explicit targets
- **AND** return only authorized matches or the exact authorized attempt, with no foreign data

#### Scenario: A valid caller has no project

- **WHEN** an active personal chat searches without a project
- **THEN** apply the existing owner ranking and result limit

#### Scenario: A queued operation loses its original authority

- **WHEN** the executing chat is archived, removed, reassigned, moved to a different project or path, or loses project access before the worker reads
- **THEN** fail both search and trace requests without history, target details or storage errors
- **AND** a valid target or supplied identity cannot restore caller access

#### Scenario: A restricted worker requests a different chat

- **WHEN** a caller whose scope is the current conversation requests a different chat or an unrelated thread
- **THEN** preserve the same-chat restriction and release no information about the requested history
- **AND** an authorized lookup in the attached chat remains available

#### Scenario: A paired grant is stale

- **WHEN** a previously authorized paired caller loses its grant before reading persisted history
- **THEN** reject the read without falling back to gateway-local or unrestricted owner access

#### Scenario: A paired chat moves within the same root

- **WHEN** a paired chat moves to a sibling path after admission while the provider, project and workspace root stay unchanged
- **THEN** deny queued search and trace requests from the old binding without disclosing history
- **AND** allow a newly admitted authorized caller in the new path, preserving grant revocation checks
