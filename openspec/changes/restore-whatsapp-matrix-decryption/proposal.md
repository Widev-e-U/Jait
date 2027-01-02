## Why

WhatsApp messages can stay unreadable even when the gateway holds the Matrix room key. A bridge bot encrypts on behalf of contacts. The Rust gateway expects the key owner to be the displayed contact and loses the encryption flag after decryption.

## What Changes

Recognize the WhatsApp bot declared in a joined Matrix room. Check the key against the bot while preserving the original contact, request missing sessions from the correct device and retry cached messages. Preserve the distinction between encrypted delivery and a failure to decrypt.

## Impact

Rust Messenger sync, pending messages, history and message projection. Existing Matrix identities, stores and client fields remain in place.
