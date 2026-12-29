## ADDED Requirements
### Requirement: Respect tool policy
The gateway SHALL apply normal tool permissions to interactive actions without mandatory individual dialogs.
#### Scenario: Full access
- **WHEN** an owner checks another owned chat with full access
- **THEN** the gateway checks ownership and returns status without prompting
#### Scenario: Guarded mode
- **WHEN** policy requires consent
- **THEN** the normal consent flow applies
### Requirement: Ask before email delivery
The gateway SHALL ask the owner in chat for each email send including Outlook drafts.
#### Scenario: Confirmation
- **WHEN** the owner chooses Send
- **THEN** only the prepared email may be delivered without a tool approval dialog
#### Scenario: No answer
- **WHEN** the question is skipped, cancelled or unavailable
- **THEN** no email is sent
