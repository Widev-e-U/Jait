## Context

The test starts an isolated mock GitHub endpoint. The signed request path accepts a standard PKCS8 PEM string.

## Decisions

Use Node's standard library to generate one fresh 2048-bit RSA key inside the test process tree. Read the PEM through a pipe. Clear the subprocess environment apart from the executable search path. Reject unsuccessful output before starting the mock. Keep the existing route assertions.

## Risks

Ensure tokens, account data and signing keys never enter evidence. Verify independent generation and signature interoperability with public output limited to test results.
