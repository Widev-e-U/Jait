## 1. Specify

- [x] 1.1 Trace the unresolved reply fields from the mail reviewer to SMTP and validate the specification before editing runtime code.

## 2. Implement

- [x] 2.1 Reuse the effective IMAP reply preparation in the mail reviewer and sender.
- [x] 2.2 Capture reviewed values in the bound effect and check them before SMTP dispatch.

## 3. Verify

- [x] 3.1 Check the shown recipient and subject against the actual sent message in an owned mailbox fixture.
- [x] 3.2 Exercise changed, unavailable, rejected and foreign-mailbox cases and verify no SMTP effect.
- [x] 3.3 Record the results against the email authorization requirements and inspect the caller and provider boundaries.
