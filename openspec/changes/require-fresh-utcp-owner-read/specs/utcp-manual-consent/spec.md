## ADDED Requirements

### Requirement: Fresh authorization for a staged manual

The gateway SHALL reject a manual stage or guarded candidate when it cannot read the gateway owner and active local chat from a fresh database view.

#### Scenario: An existing transaction retains an old owner

- **WHEN** another connection commits an ownership transfer while the caller has a previous read transaction
- **THEN** the gateway rejects staging and post-lock admission, preserves that transaction and leaves the stored manual unchanged

#### Scenario: A cursor still holds the previous view

- **WHEN** a caller with an open query still sees the previous owner despite autocommit mode
- **THEN** the gateway refuses to use that view to approve a manual change and leaves the cursor alone

#### Scenario: A clean owner read is available

- **WHEN** the current authenticated owner approves once, the chat is active and local, the target is unchanged and the operation remains live
- **THEN** the private candidate can pass validation without writing a file or granting a reusable approval

#### Scenario: A client requests a write

- **WHEN** a client invokes utcp.add_manual even after approval
- **THEN** public manual writes remain disabled
