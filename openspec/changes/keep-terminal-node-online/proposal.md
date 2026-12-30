## Why

Quitting terminal chat disconnects the paired computer. Even with the computer online, web chat rejects its remote project. A user who wants the device available between chats must be able to opt in and change that decision later.

## What Changes

- Ask once per paired gateway and device whether to disconnect after chat or run a background node. Allow changing the choice in CLI settings.
- Keep one authenticated connection available for subsequent terminal and web chats, including reconnects. Keep temporary folder grants tied to the terminal.
- Route the owner's web project chats through the gateway's existing supervised terminal tools. Keep device capabilities, project checks and consent in force.

## Impact

The published terminal launcher, paired node client, Rust chat routes and their tests change. Existing installations have no background authorization until the user chooses it.
