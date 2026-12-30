## Why

A paired user can choose a background node during setup, but typing `/settings` in terminal chat only prints instructions. They have to remember command arguments and work out separately whether their folder will still be accessible from web chat.

## What Changes

- Open a keyboard-driven settings panel in the existing terminal chat editor. Offer both node lifetimes and a separate, explicit choice for remembering the current folder.
- Make the client's existing provider, model, effort and chat mode pickers reachable from settings. Keep the commands available in scripts and in chat.
- Use the Jait prompt mark, app colors and compact labels across setup and chat while preserving the Pi editor, layout and keybindings.

## Impact

Terminal client, CLI regression tests and terminal documentation. No new credentials, storage format, permission level or gateway routes.
