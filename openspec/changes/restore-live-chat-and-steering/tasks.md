## 1. Implementation

- [x] Reconstruct the partial reply from the saved stream and keep steering receipt IDs.
- [x] Admit steering attachments under the upload budget and retain filenames for large previews.
- [x] Preserve pending ACP steering across recoverable session failures and concurrent cancellations.

## 2. Verification

- [x] Verify that the browser reopens the existing reply and appends the continuing stream.
- [ ] Verify the gateway snapshot, upload limits, and ACP fallback with focused Rust tests.
