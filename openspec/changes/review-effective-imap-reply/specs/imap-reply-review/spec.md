## ADDED Requirements

### Requirement: Bind an agent's IMAP reply to the effective recipient and subject

Before requesting consent for an IMAP reply, the gateway SHALL show the effective recipient and subject produced by the owned mailbox, with the existing sender, body and copied recipients. It SHALL verify the same effective reply before SMTP dispatch. Any difference or unresolved source SHALL require current review.

#### Scenario: An IMAP reply uses the original message to resolve its destination

- **GIVEN** an authorized agent supplies a reply body and an original message ID with no To or subject
- **WHEN** the gateway prepares the review
- **THEN** show the effective Reply-To or From and the derived reply subject
- **AND** send the displayed reply once after explicit approval if authorization and effective values still hold

#### Scenario: An agent explicitly supplies a reply recipient or subject

- **WHEN** an authorized agent supplies a recipient or subject for an IMAP reply
- **THEN** display the supplied value and keep it through dispatch
- **AND** show the remaining effective fields using the normal IMAP rules

#### Scenario: The source changes or is unavailable after review

- **WHEN** the effective reply recipient or subject changes, or the referenced message is no longer available from the reviewed mailbox
- **THEN** refuse dispatch and require a current review before another send attempt
- **AND** perform no SMTP write using the earlier approval

#### Scenario: The user rejects the reply or the mailbox is outside their authority

- **WHEN** the user rejects the consent or the agent cannot use the referenced mailbox
- **THEN** perform no SMTP write and expose no unauthorized mailbox contents
