## Decisions

Reset the terminal output cursor just before writing an answer. Scan only fresh output while the same process runs. Stop waiting on exit, user cancellation or timeout. Never start the command again. A repeated prompt gets a fresh request ID and a retry title. A sudo prompt inside SSH remains distinct from the login prompt.

Keep values in the private request path and redact all submitted values from model output. Use the existing owner-specific encrypted store. Scope each saved entry to the project, device, exact command and prompt. The terminal holds the opt-in until a successful exit. Another request for the same credential invalidates that attempt and hides saved reuse for the retry. Verification codes stay one-time. The form must start empty, masked and unchecked for every request.

## Compatibility

This intentionally extends the original one-answer behavior while preserving the original secret events and HTTP responses. The gateway still refuses to supply its credentials to a paired device. Programs that exit or disallow retries cannot be prompted again within that process. No password is sent or saved by default.
