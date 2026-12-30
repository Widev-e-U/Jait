## Approach

Add an optional `patch.includeSignature` flag to `email_draft_update`. When true, require a replacement body and use the same mailbox-specific formatting as new drafts. The caller can obtain the current body through `email_read` and preserve quoted content and HTML. Keep the existing behavior for omitted or false flags. Report an unavailable or disabled signature before patching Outlook. Reuse the existing write approval, and show the formatted body in the Rust approval preview.

The gateway reads the signature from Jait's settings for the resolved mailbox. The tool does not change signature settings or send the draft.
