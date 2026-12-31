## Context
The folder handler reads mailbox metadata after authentication and account selection.

## Decisions
Use the existing private read wrapper around the folder handler. This covers errors and successful reads without changing the mail service.

## Risks
Successful reads can contact a provider. Use only the existing isolated local mailbox fixture and synthetic accounts for binary checks.
