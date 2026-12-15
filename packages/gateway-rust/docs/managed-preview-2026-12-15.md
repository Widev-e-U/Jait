# Managed Chromium preview check on Linux, 15 December 2026

The [smoke test](../../../tests/e2e/scripts/rust-managed-preview-smoke.mjs) passed against
a local debug build of the Rust gateway. Its SHA-256 digest was
`272019fafe2bdfea0c8f60e02ddc3c1af8a971e9b0e425b17c2ad63763f726e2`.
The run used a separate database, a new owner, a loopback port and the local
`jait/sandbox-browser:recovery-v3` image. Only the single-page fixture and
test driver ran under Node. No model or external account was required.

The viewer returned a Remote Framebuffer greeting through the signed WebSocket.
A browser snapshot failed before sharing and after revocation. While shared,
Chromium exposed the page title, snapshot and CSS target, and waited for the
visible button. The fixture observed the input and select events and a 125-pixel
scroll. Ambiguous, hidden, password, replaced and stale targets were refused.
The gateway required fresh approvals for writes, navigation and PNG capture.
The authenticated screenshot endpoint returned the same bytes saved inside
the test project.

## Extended workflow and privacy checks

The expanded smoke passed on a later debug build with SHA-256 digest
`0bab2b0ebedf6fe012cdb3ef5e4c34cd01f2425bc2f901bfb55064822d47360d`.
The shared Chromium preview required a fresh decision for a click, rejected
a stale target and stopped when the owner revoked sharing. The network tool
omitted private headers and URL queries, redacted the test secret in JSON and
cleared its history. FFmpeg decoded moving images from both GIFs and the MP4.
This run captured 39, 11 and 4 frames respectively. Each file was owner-only.

The test saved a revisioned workflow, rejected an outdated revision, exercised
both refusal and approval, cancelled a run and handed the browser to the test
owner. A stale response could not reclaim control. The workflow resumed after
an explicit response to its checkpoint. The run log retained progress without
resolved inputs or extracted values.

A [loopback model fixture](../../../tests/e2e/scripts/rust-browser-task-fixture.mjs)
received only test data. It checked the request shape, refusal to transmit an
unapproved image, one-use input resumption, exact option selection, typed
extraction and redaction of provider errors. A suggested action with an invented
selector was rejected. Revoking sharing during a response suppressed the result.
This verifies how the gateway handles model requests and replies. The quality
of decisions from an external model was outside this check.

## Running the check

Run from the repository root with a local Docker daemon and the managed image.
Use `JAIT_RUST_BINARY` to select an already built executable.

```sh
node packages/gateway-rust/run.mjs build
python3 scripts/artifact-retention.py --run rust-preview-engine -- node tests/e2e/scripts/rust-managed-preview-smoke.mjs
```

The fixture checks the managed preview on one Linux host. It does not cover
standalone browser sessions, remote devices, other operating systems or a
production cutover. The separate `binary_session_routes` tests exercise
sharing changes during capture and secret-safe mode with a simulated worker.
