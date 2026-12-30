## ADDED Requirements

### Requirement: Authorize supplied reminder associations

The authenticated Rust reminder API SHALL require current ownership of each nonempty project or chat supplied for creation or editing. It SHALL use the same missing response for unknown and unauthorized targets. An edit SHALL check the reminder owner first. All native checks and the write SHALL share a transaction.

#### Scenario: An edit names a foreign target

- **WHEN** an owner changes content together with a project or chat that belongs to another account, even if the body names that account as owner
- **THEN** return the same missing response as for an unknown target of that kind
- **AND** leave all fields, timestamps and unrelated rows untouched

#### Scenario: The caller cannot edit the reminder

- **WHEN** an edit of a missing or foreign reminder also names a project or session
- **THEN** return the existing missing reminder response without disclosing any target information

#### Scenario: Ownership changes before persistence

- **WHEN** a requested native target disappears or changes owners before the write operation starts
- **THEN** reject the entire create or edit and persist no partial change
- **AND** on a database error report failure without claiming the write succeeded

#### Scenario: An existing owner updates links

- **WHEN** an owner supplies valid owned targets, clears fields or leaves them out
- **THEN** persist only requested changes and return the normal reminder representation
- **AND** preserve content and status validation, normalization, filtering and the existing creation response

#### Scenario: An injected target service is used

- **WHEN** an injected project or session service is responsible for a supplied target
- **THEN** use the authenticated owner's lookup, preserve project-before-session order and stop before the write on denial or failure
- **AND** pass the authenticated account to the injected lookup even when the request body supplies an owner
