## Why

A draft can be saved without its signature, but the Outlook draft update tool cannot add the mailbox's configured Jait signature. This forces the user to supply signature text that Jait already has.

## What Changes

- Allow an Outlook draft body update to explicitly apply the selected account's enabled Jait signature.
- Keep the existing draft ID and update only supplied fields.
- Describe when to use the saved signature in the email skill.

## Capabilities

- `outlook-draft-tools` covers updating an Outlook draft with the account's saved signature.
