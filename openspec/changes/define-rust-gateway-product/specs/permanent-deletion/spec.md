## ADDED Requirements

### Requirement: Review the impact before permanent deletion

Jait SHALL identify affected records and known copies within the user's authority, explain irreversible consequences and gaps in coverage, and allow review, narrowing and cancellation before deleting anything. It SHALL bind confirmation to the reviewed scope.

#### Scenario: An ambiguous match spans several conversations

- **WHEN** a request to forget an address matches two different addresses
- **THEN** show enough authorized context to distinguish them, identify affected original and derived records and ask which to remove
- **AND** leave all records intact if the user cancels

#### Scenario: Selective removal is impossible

- **WHEN** removing a confirmed detail would require deleting an entire attachment with unrelated content
- **THEN** explain the additional loss and leave that attachment pending unless the user approves the wider deletion

### Requirement: Erase confirmed information and prevent restoration

Jait SHALL permanently remove confirmed information wherever authorized and technically possible, including original messages, attachments, tool evidence, memories, summaries, indexes, caches, logs, synchronized replicas and backups. It SHALL preserve unrelated content and prevent stale copies from repopulating active data.

#### Scenario: A transcript mixes sensitive and unrelated content

- **WHEN** the user confirms removal of a private address in a message that also contains a project decision
- **THEN** erase the address from the stored message and derived copies, including any repetition in the deletion request
- **AND** preserve the unrelated decision and its permitted context

#### Scenario: A device reconnects with stale records

- **WHEN** an offline device reconnects after deletion
- **THEN** reconcile pending deletions before importing or serving stale records and verify removal on the device

#### Scenario: A backup cannot be edited

- **WHEN** a backup contains deleted information and cannot be selectively changed
- **THEN** report the remaining copy and any known expiry, and prevent it from restoring the information into use
- **AND** keep permanent removal from that backup unverified until confirmed

### Requirement: Verify and report deletion without retaining the deleted content

Jait SHALL check affected storage and retrieval paths independently of the deletion response. It SHALL distinguish verified removal, pending work, failures and inaccessible copies. Verification records SHALL NOT reproduce the deleted information.

#### Scenario: Search is clean but storage still contains a copy

- **WHEN** search returns no matches but a direct check finds the confirmed information in a cached summary
- **THEN** remove the remaining copy where authorized and recheck before reporting success

#### Scenario: A provider cannot verify removal

- **WHEN** local deletion is verified but an external provider cannot confirm removal
- **THEN** report the local result and the unresolved provider copy separately without claiming complete deletion
