## ADDED Requirements

### Requirement: Recheck personal mail authority at SMTP dispatch

For reviewed personal email sends through IMAP accounts the gateway SHALL require the original chat authority and approved mailbox after server resolution, before submitting the envelope after authentication and before transmitting message content. Failure to establish either SHALL stop the remaining send without automatic retry or private diagnostics.

#### Scenario: Authorization changes during outgoing server lookup

- **WHEN** a user approves a new message or reply and disables the tool, moves the chat outside its binding or changes the mailbox during server lookup
- **THEN** the gateway rejects dispatch without submitting the message to the SMTP host
- **AND** a later authorized send requires its own review

#### Scenario: Authority changes during SMTP setup

- **WHEN** the server authenticates after the reviewed chat loses authority
- **THEN** the gateway sends no envelope or content
- **AND** if authority is lost after the envelope but before the message body, the gateway withholds the body and records no accepted send

#### Scenario: The approval remains valid

- **WHEN** a reviewed message or reply remains authorized through dispatch
- **THEN** the gateway submits the reviewed recipients, subject and signed body once
- **AND** preserves cancellation, the effective reply comparison, network restrictions and handling of uncertain sends
