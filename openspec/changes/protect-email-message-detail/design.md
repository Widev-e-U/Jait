## Context
The message detail route retrieves a single email from the selected account. The list route already protects its responses.

## Decisions
Use the private read wrapper only on the GET route for a single message. Preserve the existing mailbox fixture checks for subject and body. Exercise HEAD and denied requests with the same message identifier.

## Risks
A successful fetch can access a mail server. Use the existing isolated mailbox and synthetic users. Leave tag, delete and send handlers unchanged.
