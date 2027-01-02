## 1. Terminal behavior

- [x] 1.1 Handle fresh private requests and redact all submitted values.
- [x] 1.2 Defer opt-in password storage until a successful exit and exclude one-time codes.
- [x] 1.3 Keep normal SSH retries enabled in both terminal instruction paths.

## 2. Verification

- [x] 2.1 Exercise retries, separate credentials, saved reuse and cancellation in the Rust gateway.
- [x] 2.2 Verify the web form with a rejected attempt and a new private request.
- [x] 2.3 Verify that a command which has returned control to chat still accepts a correction and redacts both answers from the terminal result.
- [x] 2.4 Validate the specification and check the focused diff.
