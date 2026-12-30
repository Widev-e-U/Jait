## ADDED Requirements

### Requirement: Limit the memory management list to verified owners

The native reminders API SHALL return engine memories only for an authenticated owner with a matching chat source. It SHALL preserve the existing response fields and filtered views. Cleanup SHALL remove only that owner's expired entries.

#### Scenario: Another account or an unverifiable source has saved data

- **WHEN** an account loads its unfiltered memories alongside entries from foreign, shared, missing and non-chat sources
- **THEN** show unexpired memories from its own chats in creation order before ordinary reminders
- **AND** disclose no content or source identifiers from other entries, even if a non-chat source ID matches an owned chat

#### Scenario: A view is narrowed or exported

- **WHEN** the user requests an archived, project-filtered or session-filtered list or a reminder export
- **THEN** preserve that view's existing omission of engine memories

#### Scenario: Expired data belongs to different users

- **WHEN** the native list prunes expired entries
- **THEN** remove only expired entries with a verified chat belonging to that owner
- **AND** preserve foreign and unresolvable rows even if they have expired

#### Scenario: A chat survives a restart

- **WHEN** a user returns after the gateway restarts with a saved memory and its owned source
- **THEN** show the memory to the same owner without changing its identity or provenance

### Requirement: Check the target when deleting one engine entry

When a reminder deletion misses, the native adapter SHALL delete only one current, unexpired engine entry with the requested ID and a verified source owned by the caller. It SHALL deny missing ownership and report success only for an affected row.

#### Scenario: A requested memory is inaccessible

- **WHEN** the requested ID is foreign, orphaned, expired, unverified or no longer owned at deletion
- **THEN** return the existing missing response and preserve both the requested record and unrelated data

#### Scenario: An owner removes a memory

- **WHEN** an authorized caller deletes a current memory after a reminder miss
- **THEN** remove that single row and report a repeated deletion as missing
- **AND** if a reminder with the same ID exists, remove that reminder first and leave the memory intact

#### Scenario: A write fails

- **WHEN** the database rejects deletion or expiry cleanup
- **THEN** report the existing service failure without exposing private data or claiming successful removal

#### Scenario: An injected memory port receives a request

- **WHEN** an authenticated list, export or deletion uses an injected memory service
- **THEN** pass the authenticated account to that service with the existing lookup arguments
