## Why

A project chat opened on a paired terminal can inherit Full Access on the web. The gateway rejects the next message because paired tools require supervision. A terminal selection updates the chat list but leaves the open web composer unchanged, and the terminal continues to use its previous selection when a web user edits or resumes the chat.

## What Changes

- Show and send the supported access level for paired project chats. Explain unsupported requests while retaining gateway enforcement.
- Share the active chat's provider, model, reasoning effort and mode between web and terminal clients on selection, session switches and reconnects.
- Keep sign-in, device credentials and folder grants local to their existing trust boundaries.

## Impact

The Rust gateway, terminal chat client and web composer change together. Existing user defaults and other projects retain their access settings.
