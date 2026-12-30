## 1. Specify

- [x] 1.1 Trace reviewed sends, mailbox preparation, destination checks and the native SMTP effect.
- [x] 1.2 Validate this change strictly before implementation.

## 2. Implement

- [x] 2.1 Bind the reviewed authority check to the prepared write and enforce it after server resolution.
- [x] 2.2 Forward the check to the native host and enforce it before envelope and content.
- [x] 2.3 Add controlled resolver, review and wire regressions.

## 3. Verify

- [x] 3.1 Check changed and unchanged authority through personal tool execution, including fresh review and denied sends.
- [x] 3.2 Verify protocol timing and inspect cancellation, network and journal behavior. Record evidence and remaining limits.
