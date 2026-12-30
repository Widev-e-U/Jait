## ADDED Requirements
### Requirement: Edit a linked Outlook draft
The mail page SHALL allow reviewing and editing an existing Outlook draft on mobile and desktop.
#### Scenario: Open and save
- **WHEN** a user opens a draft link and edits fields
- **THEN** the editor lists files and saves changes to the same draft
#### Scenario: Manage files
- **WHEN** the user adds or removes a file
- **THEN** the editor refreshes the attachment list
#### Scenario: Send
- **WHEN** the user sends a reviewed saved draft
- **THEN** the server checks the mailbox and review and rejects changed drafts
#### Scenario: Read mail
- **WHEN** the message is not a draft
- **THEN** the normal reader remains available
