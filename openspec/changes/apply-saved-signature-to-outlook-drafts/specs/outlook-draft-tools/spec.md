## ADDED Requirements

### Requirement: Apply the saved signature to an Outlook draft update

The draft update tool SHALL add the selected mailbox's enabled Jait signature to the supplied body when explicitly requested. It SHALL preserve the draft identity and omitted fields and use the existing mailbox write authorization.

#### Scenario: An existing draft needs its signature

- **WHEN** an authorized draft update supplies a body and requests the saved signature
- **THEN** the gateway writes the body with the mailbox's saved signature to the same draft
- **AND** the existing write review shows the composed body where server-side mail review is available

#### Scenario: A signature cannot be applied

- **WHEN** a caller requests the signature without a replacement body, or the selected account has no enabled signature
- **THEN** the tool returns a specific error without writing to Outlook

#### Scenario: A regular edit omits signature application

- **WHEN** an authorized draft update omits the signature flag or sets it to false
- **THEN** the tool updates the supplied draft fields as before
