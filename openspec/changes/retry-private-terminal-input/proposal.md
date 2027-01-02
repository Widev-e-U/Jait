## Why

After the first private answer, the terminal stopped looking for input. A user who mistyped an SSH or sudo password could be left with a running command and no way to correct it in chat. Restricting SSH to one password prompt also closes the session before a correction is possible.

## What Changes

- Ask the owner privately for each fresh password, passphrase or verification code prompt on the same running command.
- Let users explicitly remember a reusable password after a successful command and choose whether to use it on a later matching request.
- Keep SSH retries enabled in guidance for both native and external chats. Respect command options, cancellation and time limits.

## Impact

The Rust gateway handles terminal input and encrypted storage. The existing web form above the composer and the notification in a different chat handle private replies. No change to device authority, the browser, or automatic execution of commands.
