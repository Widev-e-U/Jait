- [x] 1.1 Validate the proposal and check current module visibility.
- [x] 1.2 Route temporary search through the narrow runtime export.
- [x] 1.3 Compile the offline binary and check the unchanged search arguments.
- [x] 1.4 Verify temporary storage counts through the binary with SQLite integer decoding.

## Verification

The 80-change strict audit `7b3762b7-bdd4-49d9-b4b5-ae8b9c2e0544` included this change. Source inspection `34b0b043-b863-415a-933a-840aaf0020d1` confirmed the crate-only export and the same transaction, owner, session, query, limit and context flags at the caller. The fixture decodes both SQLite counts as signed 64-bit integers and checks the database and write-ahead log bytes. [Strict validation](../../../.jait/artifacts/bible-acp-edit-01a2bd25/bible-mapped-strict-rerun-29OKX9.log) · [Runtime export](../../../packages/gateway-rust/src/runtime/mod.rs) · [Temporary route](../../../packages/gateway-rust/src/routes/chat_temporary.rs) · [Authenticated test](../../../packages/gateway-rust/tests/binary_session_routes.rs)

The verified offline run `4aef9f6d-0b5c-4a85-b6ad-8960508bbcfb` passed `temporary_chat_routes_keep_live_context_private_through_restart` with unchanged inputs. The mounted run `73014fd8-b40e-4d7d-a927-a8a2aba44d19` passed the read-only memory case and the active stream revocation case. [Offline report](../../../.jait/artifacts/gateway-rust/matrix-batch-590l20ze/report.json) · [Mounted log](../../../.jait/artifacts/bible-acp-edit-01a2bd25/temporary-chat-mounted-cargo-KKxWNG.log)
