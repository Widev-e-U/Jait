## ADDED Requirements

### Requirement: Confirm removal before reporting success

The native gateway SHALL confirm absence of the requested project and member pair within the authorized removal transaction. It SHALL return success only after commit and SHALL preserve idempotent retries and the existing owner checks.

#### Scenario: An owner removes a member twice

- **WHEN** an active project's owner removes a member and repeats the request
- **THEN** return HTTP 204 both times and leave the selected membership absent
- **AND** deny subsequent member access to shared chats in that project and preserve unrelated memberships

#### Scenario: A delete leaves the membership present

- **WHEN** SQLite silently skips the removal or restores the same pair during deletion
- **THEN** roll back the transaction and return the existing generic database failure without private details
- **AND** preserve the original membership and allow an authorized retry after the fault clears

#### Scenario: The caller lacks authority

- **WHEN** a member tries to remove a member, or the owner targets their own account
- **THEN** retain the existing HTTP 404 or HTTP 400 denial respectively and leave membership unchanged
