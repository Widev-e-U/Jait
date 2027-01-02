## Decision

Use the shared request parser with its JSON object check after authentication. Check only the occurrence count of the decoded recoveryKey field. Keep the ordinary parser responsible for content type, size, malformed JSON and forbidden properties. Keep the existing schema and restore service responsible for the value. Never include a submitted key in an error.

## Verification

Run the retired handler and decoder with an injected request and a fake restore service in a networkless container. Compare literal, escaped, identical and reverse-order repetitions against single-key and malformed input. In the Rust binary, use the public sequential-byte test vector and existing Messenger helpers to encrypt a single synthetic session and event. Count version and key requests at the loopback fixture. Require the exact authorized request, version and restored message. Keep the original placeholder and incomplete version as rejection controls.

The test file also supports the Teams passkey comparison. Check that behavior separately against the current handler and reference. No result grants credit to the entire Messenger service.
